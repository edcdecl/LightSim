#![warn(clippy::pedantic)]

mod args;
mod output;

fn main() {
    let args = args::parse();

    eprintln!("{args:#?}");
}
