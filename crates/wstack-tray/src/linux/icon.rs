//! The icon as a bar of Linux has it.

use crate::{Picture, Tray};
use libappindicator::{AppIndicator, AppIndicatorStatus};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use tray_icon::menu::ContextMenu;

/// `tray-icon` gives each picture a folder of its own. GTK, which draws the icon while there is no
/// bar, looks for each picture in every folder it was ever given, so here they have one for good.
pub struct Icon {
    indicator: AppIndicator,
    pictures: Pictures,
    /// The indicator shows it but does not keep it.
    menu: Option<Box<dyn ContextMenu>>,
}

impl Icon {
    pub fn new<A>(tray: &Tray<A>, menu: Option<Box<dyn ContextMenu>>) -> io::Result<Self> {
        let folder = super::folder()?.join(format!("{}-pictures", tray.name));
        // One that was killed leaves its own there.
        if folder.exists() {
            fs::remove_dir_all(&folder)?;
        }
        let mut pictures = Pictures::new(folder);
        let name = pictures.name(&tray.first.picture)?;
        // A bar keeps by it which icons are shown. It is the one that `tray-icon` gave.
        let id = format!("tray-icon tray app {}", tray.name);
        let folder = pictures.folder.to_string_lossy();
        let mut indicator = AppIndicator::with_path(&id, &name, &folder);
        indicator.set_status(AppIndicatorStatus::Active);
        let mut icon = Self {
            indicator,
            pictures,
            menu: None,
        };
        icon.set_menu(menu);
        Ok(icon)
    }

    /// Without one it keeps the last: an indicator cannot be without a menu again.
    pub fn set_menu(&mut self, menu: Option<Box<dyn ContextMenu>>) {
        if let Some(menu) = menu {
            self.indicator.set_menu(&mut menu.gtk_context_menu());
            self.menu = Some(menu);
        }
    }

    pub fn set_picture(&mut self, picture: &Picture) -> io::Result<()> {
        let name = self.pictures.name(picture)?;
        self.indicator.set_icon_full(&name, "tray icon");
        Ok(())
    }

    /// A bar of Linux has no text over an icon.
    #[allow(clippy::unused_self, clippy::unnecessary_wraps)] // As on Windows.
    pub fn set_over(&self, _over: &str) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Icon {
    fn drop(&mut self) {
        self.indicator.set_status(AppIndicatorStatus::Passive);
    }
}

/// How many pictures are kept.
const MOST: usize = 100;

/// The pictures as files. Each different one is written once, and is named again when it comes back.
struct Pictures {
    folder: PathBuf,
    /// The one that was used last is the last.
    kept: Vec<(Picture, String)>,
    /// How many were written. A bar remembers a picture by its name, so no name comes back with
    /// another picture.
    count: u64,
}

impl Pictures {
    fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            kept: Vec::new(),
            count: 0,
        }
    }

    /// The name of its file, without the ending.
    fn name(&mut self, picture: &Picture) -> io::Result<String> {
        if let Some(place) = self.kept.iter().position(|(kept, _)| kept == picture) {
            let known = self.kept.remove(place);
            // Somebody may have cleaned up.
            if self.file(&known.1).is_file() {
                let name = known.1.clone();
                self.kept.push(known);
                return Ok(name);
            }
        }
        let name = format!("picture-{}-{}", std::process::id(), self.count);
        self.count += 1;
        fs::create_dir_all(&self.folder)?;
        write(picture, &self.file(&name))?;
        self.kept.push((picture.clone(), name.clone()));
        if self.kept.len() > MOST {
            let (_, oldest) = self.kept.remove(0);
            // It may be gone already.
            let _ = fs::remove_file(self.file(&oldest));
        }
        Ok(name)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.folder.join(name).with_extension("png")
    }
}

impl Drop for Pictures {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

fn write(picture: &Picture, file: &Path) -> io::Result<()> {
    let file = io::BufWriter::new(File::create(file)?);
    let mut png = png::Encoder::new(file, picture.size, picture.size);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    let mut png = png.write_header()?;
    png.write_image_data(&picture.pixels)?;
    png.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(number: u32) -> Picture {
        let [_, red, green, blue] = number.to_be_bytes();
        Picture::draw(2, |x, _| (x == 0).then_some([red, green, blue]))
    }

    fn files(pictures: &Pictures) -> usize {
        fs::read_dir(&pictures.folder).unwrap().count()
    }

    #[test]
    fn after_thousands_of_pictures_only_the_last_are_kept() {
        let folder = tempfile::tempdir().unwrap();
        let mut pictures = Pictures::new(folder.path().join("pictures"));
        let always = pictures.name(&picture(0)).unwrap();
        let mut last = always.clone();
        for number in 1..5000 {
            last = pictures.name(&picture(number)).unwrap();
            assert_eq!(pictures.name(&picture(0)).unwrap(), always);
        }
        assert_eq!((files(&pictures), pictures.kept.len()), (MOST, MOST));
        // One that is not kept any more has another name, which no other had.
        assert_eq!(pictures.name(&picture(4999)).unwrap(), last);
        let again = pictures.name(&picture(1)).unwrap();
        assert!(again.ends_with("-5000"), "{again}");
        drop(pictures);
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_picture_that_comes_back_is_not_written_again() {
        let folder = tempfile::tempdir().unwrap();
        let mut pictures = Pictures::new(folder.path().join("pictures"));
        let names = [1, 2, 1, 2].map(|number| pictures.name(&picture(number)).unwrap());
        assert_eq!(names[..2], names[2..]);
        assert_ne!(names[0], names[1]);
        assert_eq!(files(&pictures), 2);
        // Unless its file is gone.
        fs::remove_dir_all(&pictures.folder).unwrap();
        let name = pictures.name(&picture(1)).unwrap();
        assert!(pictures.file(&name).is_file());
        assert_eq!(files(&pictures), 1);
    }

    #[test]
    fn a_file_has_the_picture() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("x.png");
        write(&picture(0x01_02_03), &file).unwrap();
        let read = io::BufReader::new(File::open(file).unwrap());
        let mut read = png::Decoder::new(read).read_info().unwrap();
        let mut pixels = vec![0; read.output_buffer_size().unwrap()];
        let read = read.next_frame(&mut pixels).unwrap();
        assert_eq!((read.width, read.height), (2, 2));
        assert_eq!(pixels, picture(0x01_02_03).pixels);
    }
}
