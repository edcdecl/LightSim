# LightSim

Simulates light as waves. A beam shines through a glass disc, which bends each color by a different amount and splits the
light into a rainbow.

![A white beam enters a glass disc from above and comes out split into red, yellow, green and blue](docs/light.jpg)

Every pixel is pulled toward the average of its neighbors, so waves spread out by themselves. Glass is an area that reacts
more slowly, and a little differently for red, green and blue. Bending, colors, reflections and the stripes next to the beam
all come from that one rule. Like on film, the picture shows all the light that has arrived so far.

Originally made by [luna.judah](https://snap.berkeley.edu/project?username=luna%2ejudah&projectname=Light%20simulation).

## Installing

You need [Rust](https://rustup.rs) 1.95 or newer.

```sh
git clone https://github.com/edcdecl/LightSim
cd LightSim
RUSTFLAGS="-C target-cpu=native" cargo install --path .
```

`target-cpu=native` makes it a lot faster by using everything your CPU supports. If you want to copy the program to a
computer with an older CPU, leave that part out.

## Using it

Save 300 images. The folder has to exist:

```sh
mkdir out
light-sim --frames 300 -o out/{:05}.png
```

Watch it live with `ffplay`, which comes with [FFmpeg](https://ffmpeg.org):

```sh
light-sim -o - | ffplay -
```

Make a video:

```sh
light-sim --frames 300 -o - | ffmpeg -framerate 60 -i - -pix_fmt yuv420p light.mp4
```

Without `--frames`, it keeps going until you press Ctrl-C. The images that are already drawn are still written, and pressing
it again quits right away.

### Outputs

`-o` can be given more than once, and all outputs get the same frames:

| Output | Writes |
|---|---|
| `-o out/{:05}.png` | one file per frame: `out/00000.png`, `out/00001.png`, ... |
| `-o frames.tar` | one file with all images in it |
| `-o -` | images to stdout, for other programs |
| `-o png,compression=high:out/{}.png` | smaller files, but a lot slower |
| `-o tar,name=run1/{:05}.ppm:ppm:frames.tar` | a `tar` with its own format and names |

The formats are `png`, `ppm` and `raw`. `light-sim --help` explains all options and everything that names can have in them.

### Settings

| Option | Changes |
|---|---|
| `--size 1920x1080` | the size of the picture. Video needs even numbers |
| `--batch 4` | steps per frame. Fewer make the light move more slowly and smoothly |
| `--glass-mass 0.5` | how strongly the glass bends light. 1 doesn't bend it at all |
| `--color-shifts=0.1,0,-0.1` | how differently it bends red, green and blue |
| `--light-steps 1000` | how long the light stays on |
| `--light-period 12` | the length of the waves |
| `--exposure 0.001` | how quickly the picture gets brighter |
| `--status` | prints the speed every half second |

### Tips

- **Process each image as soon as it's finished**, with GNU tar. The command gets the image on stdin, and its name in
  `$TAR_FILENAME`:

  ```sh
  light-sim -o tar:png:- | tar x --to-command='COMMAND'
  ```

- **PowerShell** before version 7.4 corrupts data in pipes. Write to files there, or use `cmd`.
- **Scripts** can check the exit code: 0 if every frame was written, 1 after an error, 130 after Ctrl-C, and 141 if the
  program reading the output ended early.

## Speed

On a Ryzen 9 5950X, it draws and saves about 360 PNGs per second at the default size of 800x800. Large pictures are much
slower, at about 25 frames per second for 1920x1080.

## Development

```sh
cargo test                   # quick tests
cargo test --test reference  # compares with an image from the original C++ version

# measures the speed, and compares it with the last time
RUSTFLAGS="-C target-cpu=native" cargo bench
```

That version is on the [`cxx`](https://github.com/edcdecl/LightSim/tree/cxx) branch.
