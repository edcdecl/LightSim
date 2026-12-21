# LightSim

Simulates light as waves.
A beam shines through a glass disc, which bends each color by a different amount and splits the light into a rainbow.

![A white beam enters a glass disc from above and comes out split into red, yellow, green and blue](docs/light.jpg)

Every pixel is pulled toward the average of its neighbors, so waves spread out by themselves.
Glass is an area that reacts more slowly, and a little differently for red, green and blue.
Bending, colors, reflections and the stripes next to the beam all come from that one rule.
Like on film, the picture shows all the light that has arrived so far.

Originally made by [luna.judah](https://snap.berkeley.edu/project?username=luna%2ejudah&projectname=Light%20simulation).

## Installing

You need [Rust](https://rustup.rs) 1.95 or newer.

```sh
git clone https://github.com/edcdecl/LightSim
cd LightSim
RUSTFLAGS="-C target-cpu=native" cargo install --path .
```

`target-cpu=native` makes it a lot faster by using everything your CPU supports.
If you want to copy the program to a computer with an older CPU, leave that part out.

## Using it

Save 300 images.
The folder has to exist:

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

Without `--frames`, it keeps going until you press Ctrl-C.
The images that are already drawn are still written, and pressing it again quits right away.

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
| `--glass-mass 0.7` | how strongly glass bends light. 1 doesn't bend it at all, and below 0.7, it needs longer waves |
| `--color-shifts=0.1,0,-0.1` | how differently it bends red, green and blue |
| `--light-steps 1000` | how long the light stays on |
| `--light-period 12` | the length of the waves |
| `--exposure 0.001` | how quickly the picture gets brighter |
| `--edge classic` | light that leaves on the left or right comes back on the other side, a row off, like in the original version. The default is `reflect` |
| `--status` | prints the speed every half second |
| `--dump-schedule schedule.png` | instead of simulating, draws how the threads split up the work of one frame |

### Objects

`--object` replaces the glass disc, and can be given more than once:

![A glass disc with a sharp rainbow, a mirror that sends the beam to the right, a red filter, and a prism](docs/objects.jpg)

```sh
# strong glass, which needs longer waves
light-sim --glass-mass 0.5 --light-period 16 -o - | ffplay -

# a mirror
light-sim --object polygon,points=120/300/330/510/320/520/110/310,material=mirror -o - | ffplay -

# a filter that swallows green and blue
light-sim --object rectangle,x=230,y=400,width=300,height=60,absorb=0/0.02/0.02 -o - | ffplay -

# a prism
light-sim --object polygon,points=100/250/420/520/100/520 -o - | ffplay -
```

Shapes are `circle`, `ellipse`, `rectangle` and `polygon`, and materials are `glass`, `mirror` and `black`.
Each can be changed with `mass`, `absorb` and `tint`.
Objects made of the same material can overlap, to make new shapes. `--object none` leaves out the disc, and `light-sim --help` has the details.

### Lights

`--light` replaces the light at the top, and can be given more than once too. `X/Y` is a point, and `X/Y/X/Y` is a line that shines to both sides:

![Two points of light make a fan of bright and dark stripes, and a beam that shines to the right through a glass disc](docs/lights.jpg)

```sh
# the double-slit experiment
light-sim --light 60/370 --light 60/430 --light-period 16 --exposure 0.008 --object none -o - | ffplay -

# a beam to the right, with something black behind it
light-sim --light 100/300/100/420 --object rectangle,x=92,y=360,width=12,height=150,material=black \
          --object circle,x=400,y=420,radius=160 -o - | ffplay -
```

Single points and slanted lines look best with a longer `--light-period`, because short waves are barely bigger than a pixel.

### Saving and continuing

`--sim-save` saves the simulation when the run ends, also after Ctrl-C or when an output is closed. `--sim-resume` continues it later, and the frame numbers continue where they stopped:

```sh
light-sim --frames 300 --sim-save run.sim -o out/{:05}.png
light-sim --frames 300 --sim-resume run.sim --sim-save run.sim -o out/{:05}.png
```

The file only has the waves, not the scene, so give the same options again.
The size has to be the same.
A file is 36 bytes for each pixel, which is 75 MB at 1920x1080.

### Tips

- **Process each image as soon as it's finished**, with GNU tar.
  The command gets the image on stdin, and its name in `$TAR_FILENAME`:

  ```sh
  light-sim -o tar:png:- | tar x --to-command='COMMAND'
  ```

- **PowerShell** before version 7.4 corrupts data in pipes.
  Write to files there, or use `cmd`.
- **Scripts** can check the exit code: 0 if every frame was written, 1 after an error, 130 after Ctrl-C, and 141 if the program reading the output ended early.

## Speed

PNGs drawn and encoded per second on a Ryzen 9 5950X:

| Size | Images per second |
|---|---|
| 800x800 (default) | 380 |
| 1920x1080 | 55 |
| 3840x2160 | 15 |

## Development

```sh
cargo test                   # quick tests
cargo test --test reference  # compares with an image from the original C++ version

# measures the speed, and compares it with the last time
RUSTFLAGS="-C target-cpu=native" cargo bench
```

That version is on the [`cxx`](https://github.com/edcdecl/LightSim/tree/cxx) branch.
