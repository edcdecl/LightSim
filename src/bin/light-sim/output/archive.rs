//! Writes images as separate files in a tar.

use std::io::{self, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crossbeam::channel::Receiver;
use tar::{EntryType, Header};

use super::Error;
use super::image::ImageRef;
use super::spec::PathTemplate;
use super::target::OpenStream;

/// Everything in a tar takes up a whole number of blocks.
const BLOCK: usize = 512;

/// Makes the header that comes before a file. Fails if the name can't be used in a tar, for example because it's too long.
pub fn header(name: &Path, size: u64) -> io::Result<Header> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();

    let mut header = Header::new_gnu();

    header.set_path(name)?;
    header.set_size(size);
    header.set_mode(0o644);
    header.set_mtime(now.as_secs());
    header.set_entry_type(EntryType::Regular);
    header.set_cksum();

    Ok(header)
}

/// Each image can be read as soon as it's written. If the program is killed, all images that were complete are still usable.
pub fn write(name: &PathTemplate, mut stream: OpenStream, images: Receiver<ImageRef>) -> Result<(), Error> {
    for image_ref in images {
        let frame = image_ref.frame();
        let len = image_ref.len();

        stream.write(|to| {
            let header = header(&name.path(frame.index, frame.time), len as u64)?;

            to.write_all(header.as_bytes())?;
            image_ref.write(to)?;
            to.write_all(&[0; BLOCK][..len.next_multiple_of(BLOCK) - len])
        })?;
    }

    // two empty blocks mark the end
    stream.write(|to| to.write_all(&[0; 2 * BLOCK]))
}
