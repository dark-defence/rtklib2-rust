//! Files of products by a path with key words of time and `*`, on made-up files in a
//! folder of the temporary files.

use std::path::{Path, PathBuf};

use rtklib2_core::time::Time;
use rtklib2_stream::product_files::{product_paths, read_earth_orientation};

/// A folder of its own for one test; it is removed at the end of the test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path =
            std::env::temp_dir().join(format!("rtklib2-product-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn add(&self, name: &str, text: &[u8]) {
        std::fs::write(self.0.join(name), text).unwrap();
    }

    fn path(&self, name: &str) -> String {
        format!("{}/{name}", self.0.to_str().unwrap())
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tides_file(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/tides")
        .join(name);
    std::fs::read(path).unwrap()
}

fn mjd_of(files: &rtklib2_stream::product_files::EarthOrientationFiles) -> Vec<f64> {
    files.table.records().iter().map(|r| r.mjd).collect()
}

#[test]
fn key_words_of_the_start_a_pattern_and_the_extension() {
    let folder = Folder::new("pattern");
    folder.add("eop_2026_b.erp", &tides_file("eop2026_2.erp"));
    folder.add("eop_2026_a.ERP", &tides_file("eop2026_1.erp"));
    // A file that matches the pattern and has other records.
    folder.add("eop_2026_c.txt", &tides_file("eop2026_1.erp"));
    folder.add("eop_2025_a.erp", &tides_file("eop2026_1.erp"));
    let start = Time::from_mjd(61340.0).unwrap();
    let path = folder.path("eop_%Y_*");
    let names = product_paths(&path, Some(start), &[".erp", ".ERP"]).unwrap();
    assert_eq!(
        names,
        [folder.path("eop_2026_a.ERP"), folder.path("eop_2026_b.erp")]
    );
    let got = read_earth_orientation(&path, Some(start)).unwrap();
    assert_eq!(got.paths, names);
    assert_eq!(got.failed, None);
    // Both files, in the order of the dates.
    assert_eq!(mjd_of(&got), [61338.5, 61339.5, 61340.5, 61341.5]);
}

#[test]
fn without_a_start_time_a_key_word_matches_no_file() {
    let folder = Folder::new("no-start");
    folder.add("eop_2026.erp", &tides_file("eop2026_1.erp"));
    let got = read_earth_orientation(&folder.path("eop_%Y.erp"), None).unwrap();
    assert_eq!(got.paths, Vec::<String>::new());
    assert!(got.table.records().is_empty());
    assert_eq!(got.failed, None);
}

/// `%r` and `%b` stay in the path, so a file of that name is taken.
#[test]
fn the_names_of_rover_and_base_stay() {
    let folder = Folder::new("names");
    folder.add("eop_%r%b.erp", &tides_file("eop2026_1.erp"));
    let got = read_earth_orientation(&folder.path("eop_%r%b.erp"), None).unwrap();
    assert_eq!(got.table.records().len(), 2);
}
