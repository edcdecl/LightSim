//! Writes each frame to its own file.

use std::fs::File;

use super::Error;
use super::frame::FrameRef;
use super::image::ImageWriter;
use super::spec::{PathTemplate, Stream};

/// Writes frames until there are no more. Several threads can do this with the same queue.
pub fn write_images(
    writer: &mut ImageWriter,
    template: &PathTemplate,
    frames: impl IntoIterator<Item = FrameRef>,
) -> Result<(), Error> {
    for frame_ref in frames {
        let path = template.path(frame_ref.index, frame_ref.time);

        let result = match File::create(&path) {
            Ok(mut file) => writer.write(&frame_ref, &mut file).map_err(|source| Error::Write {
                stream: Stream::Path(path),
                source,
            }),

            Err(source) => Err(Error::Open {
                stream: Stream::Path(path),
                source,
            }),
        };

        result?;
    }

    Ok(())
}
