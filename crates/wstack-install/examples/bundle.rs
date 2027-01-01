//! Writes the installer into a bundle, as an application does: `bundle <folder> <version>`. There the
//! version is the application's own, `env!("CARGO_PKG_VERSION")`.

fn main() -> std::io::Result<()> {
    let args: Vec<_> = std::env::args().collect();
    wstack_install::write(args[1].as_ref(), &args[2])
}
