//! `--sim-save` and `--sim-resume`: a simulation in a file, to continue it later.

use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use light_sim::{ChannelState, SimulationState, Size};

/// The first bytes of every file, so that other files aren't mistaken for one.
const MAGIC: [u8; 8] = *b"lightsim";

/// Changes whenever the format does. Files of other versions can't be read.
const VERSION: u32 = 1;

/// Bytes before the waves: the magic, the version, the width, the height, the steps and the next frame.
const HEADER_LEN: u64 = 8 + 4 + 4 + 4 + 8 + 8;

/// Arrays of floats for each pixel: heights, velocities and light, for red, green and blue.
const ARRAYS: u64 = 3 * 3;

/// A saved simulation, and where its frames continue.
pub struct Snapshot {
    pub state: SimulationState,

    /// The number of the next frame to draw.
    pub next_frame: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum SnapshotError {
    #[error("can't read {}: {source}", path.display())]
    Read { path: PathBuf, source: io::Error },

    #[error("can't save the simulation to {}: {source}", path.display())]
    Write { path: PathBuf, source: io::Error },

    #[error("{} isn't a saved simulation", path.display())]
    NotASnapshot { path: PathBuf },

    #[error("{} was saved in version {version} of the format, but this program can only read version {VERSION}", path.display())]
    Version { path: PathBuf, version: u32 },

    #[error("{} is {actual} bytes long instead of {expected}, so it's damaged or incomplete", path.display())]
    WrongLength { path: PathBuf, actual: u64, expected: u64 },
}

/// Writes the snapshot into a temporary file next to `path`, and then renames it, so that a crash can't destroy a file that's
/// already there, for example the one that this run continued from. The name is used as it's given.
pub fn write(path: &Path, snapshot: &Snapshot) -> Result<(), SnapshotError> {
    let error = |source| SnapshotError::Write { path: path.to_owned(), source };

    let folder = match path.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };

    let mut builder = tempfile::Builder::new();
    builder.prefix(".light-sim-").suffix(".tmp");

    // tempfile makes files that only the user can read, unlike every other file this program writes
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        builder.permissions(fs::Permissions::from_mode(0o666));
    }

    let mut file = builder.tempfile_in(folder).map_err(error)?;

    let mut writer = BufWriter::new(file.as_file_mut());
    write_contents(&mut writer, snapshot).map_err(error)?;
    writer.flush().map_err(error)?;
    drop(writer);

    file.persist(path).map_err(|persist_error| error(persist_error.error))?;

    Ok(())
}

fn write_contents(writer: &mut impl Write, snapshot: &Snapshot) -> io::Result<()> {
    let state = &snapshot.state;

    writer.write_all(&MAGIC)?;
    writer.write_all(&VERSION.to_le_bytes())?;
    writer.write_all(&state.size.width.get().to_le_bytes())?;
    writer.write_all(&state.size.height.get().to_le_bytes())?;
    writer.write_all(&state.steps.to_le_bytes())?;
    writer.write_all(&snapshot.next_frame.to_le_bytes())?;

    for channel in &state.channels {
        for floats in [&channel.heights, &channel.velocities, &channel.light] {
            write_floats(writer, floats)?;
        }
    }

    Ok(())
}

/// Reads a snapshot that [`write`] wrote. The length of the file is checked before anything big is read, so that a damaged
/// file can't make it run out of memory.
pub fn read(path: &Path) -> Result<Snapshot, SnapshotError> {
    let read_error = |source| SnapshotError::Read { path: path.to_owned(), source };
    let not_a_snapshot = || SnapshotError::NotASnapshot { path: path.to_owned() };

    let file = File::open(path).map_err(read_error)?;
    let actual = file.metadata().map_err(read_error)?.len();

    if actual < HEADER_LEN {
        return Err(not_a_snapshot());
    }

    let mut reader = BufReader::new(file);

    let mut magic = [0; MAGIC.len()];
    reader.read_exact(&mut magic).map_err(read_error)?;

    if magic != MAGIC {
        return Err(not_a_snapshot());
    }

    let version = read_u32(&mut reader).map_err(read_error)?;

    if version != VERSION {
        return Err(SnapshotError::Version { path: path.to_owned(), version });
    }

    let width = read_u32(&mut reader).map_err(read_error)?;
    let height = read_u32(&mut reader).map_err(read_error)?;
    let size = Size::try_from_u32(width, height).ok_or_else(not_a_snapshot)?;

    let steps = read_u64(&mut reader).map_err(read_error)?;
    let next_frame = read_u64(&mut reader).map_err(read_error)?;

    let pixels = u64::from(width) * u64::from(height);
    let expected = pixels.checked_mul(ARRAYS * 4).and_then(|bytes| bytes.checked_add(HEADER_LEN));

    if expected != Some(actual) {
        return Err(SnapshotError::WrongLength {
            path: path.to_owned(),
            actual,
            expected: expected.unwrap_or(u64::MAX),
        });
    }

    let pixels = usize::try_from(pixels).map_err(|_| not_a_snapshot())?;
    let mut channels = Vec::with_capacity(3);

    for _ in 0..3 {
        channels.push(ChannelState {
            heights: read_floats(&mut reader, pixels).map_err(read_error)?,
            velocities: read_floats(&mut reader, pixels).map_err(read_error)?,
            light: read_floats(&mut reader, pixels).map_err(read_error)?,
        });
    }

    let Ok(channels) = channels.try_into() else {
        unreachable!("there are three colors");
    };

    Ok(Snapshot {
        state: SimulationState { size, steps, channels },
        next_frame,
    })
}

fn read_u32(reader: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0; 4];
    reader.read_exact(&mut bytes)?;

    Ok(u32::from_le_bytes(bytes))
}

fn read_u64(reader: &mut impl Read) -> io::Result<u64> {
    let mut bytes = [0; 8];
    reader.read_exact(&mut bytes)?;

    Ok(u64::from_le_bytes(bytes))
}

/// Writes floats as little-endian bytes, without copying them on CPUs that store them like that anyway.
fn write_floats(writer: &mut impl Write, floats: &[f32]) -> io::Result<()> {
    if cfg!(target_endian = "little") {
        return writer.write_all(bytemuck::cast_slice(floats));
    }

    for float in floats {
        writer.write_all(&float.to_le_bytes())?;
    }

    Ok(())
}

/// Reads this many floats that [`write_floats`] wrote.
fn read_floats(reader: &mut impl Read, count: usize) -> io::Result<Box<[f32]>> {
    let mut floats = vec![0.0_f32; count].into_boxed_slice();
    reader.read_exact(bytemuck::cast_slice_mut(&mut floats))?;

    if cfg!(target_endian = "big") {
        for float in &mut floats {
            *float = f32::from_bits(u32::from_le(float.to_bits()));
        }
    }

    Ok(floats)
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use light_sim::{DEFAULT_SETTINGS, Material, Scene, Simulation};

    use super::*;

    fn snapshot() -> Snapshot {
        let scene = Scene::with_disc(Size::from_u32(30, 20), Material::GLASS);
        let mut simulation = Simulation::with_threads(&scene, NonZeroUsize::new(2).unwrap(), DEFAULT_SETTINGS);
        simulation.advance(50);

        Snapshot { state: simulation.into_state(), next_frame: 7 }
    }

    #[test]
    fn snapshots_come_back_unchanged() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("saved");
        let saved = snapshot();

        write(&path, &saved).unwrap();
        let read_back = read(&path).unwrap();

        assert!(read_back.state == saved.state);
        assert_eq!(read_back.next_frame, 7);

        // saving over the file that was read, like a run that continues from it and saves again
        write(&path, &read_back).unwrap();
        assert!(read(&path).unwrap().state == saved.state);

        // nothing is left behind
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn files_have_normal_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("saved");
        let other = folder.path().join("other");

        write(&path, &snapshot()).unwrap();
        File::create(&other).unwrap();

        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), mode(&other));
    }

    #[test]
    fn damaged_files_are_errors() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("saved");

        write(&path, &snapshot()).unwrap();
        let good = fs::read(&path).unwrap();

        let read_changed = |change: &dyn Fn(&mut Vec<u8>)| {
            let mut bytes = good.clone();
            change(&mut bytes);
            fs::write(&path, bytes).unwrap();
            read(&path)
        };

        assert!(matches!(read_changed(&|bytes| *bytes = b"P6 30 20 255\n".to_vec()), Err(SnapshotError::NotASnapshot { .. })));
        assert!(matches!(read_changed(&|bytes| bytes[0] = b'L'), Err(SnapshotError::NotASnapshot { .. })));
        assert!(matches!(read_changed(&|bytes| bytes[8] = 2), Err(SnapshotError::Version { version: 2, .. })));
        assert!(matches!(read_changed(&|bytes| bytes[12..16].fill(0)), Err(SnapshotError::NotASnapshot { .. })));
        assert!(matches!(read_changed(&|bytes| { bytes.pop(); }), Err(SnapshotError::WrongLength { .. })));
        assert!(matches!(read_changed(&|bytes| bytes.push(0)), Err(SnapshotError::WrongLength { .. })));

        // a huge size must not be read, or even allocated
        assert!(matches!(read_changed(&|bytes| bytes[12..20].fill(0xff)), Err(SnapshotError::WrongLength { .. })));

        assert!(matches!(read(&folder.path().join("missing")), Err(SnapshotError::Read { .. })));
    }
}
