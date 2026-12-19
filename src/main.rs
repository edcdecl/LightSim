#![warn(clippy::pedantic)]

mod args;

fn main() {
    let args = args::parse();

    eprintln!("{args:#?}");
}
