use std::io;
use std::path::{Path, PathBuf};

pub const RETAINED_LOG_FILE_COUNT: usize = 5;

fn rotated_log_path(log_file: &Path, generation: usize) -> PathBuf {
    let mut rotated = log_file.as_os_str().to_owned();
    rotated.push(format!(".{generation}"));
    PathBuf::from(rotated)
}

pub fn rotate_log_file(log_file: &Path) -> io::Result<()> {
    match std::fs::remove_file(rotated_log_path(log_file, RETAINED_LOG_FILE_COUNT)) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }

    for generation in (2..=RETAINED_LOG_FILE_COUNT).rev() {
        let previous = rotated_log_path(log_file, generation - 1);
        if previous.exists() {
            std::fs::rename(&previous, rotated_log_path(log_file, generation))?;
        }
    }

    if log_file.exists() {
        std::fs::rename(log_file, rotated_log_path(log_file, 1))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::write(path, text).expect("write");
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).expect("read")
    }

    #[test]
    fn missing_log_is_not_an_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        rotate_log_file(&dir.path().join("a.log")).expect("rotate");
        assert!(!dir.path().join("a.log.1").exists());
    }

    #[test]
    fn current_log_becomes_generation_one() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("a.log");
        write(&log, "now");
        rotate_log_file(&log).expect("rotate");
        assert!(!log.exists());
        assert_eq!(read(&dir.path().join("a.log.1")), "now");
    }

    #[test]
    fn generations_advance_and_the_fifth_is_dropped() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("a.log");
        write(&log, "g0");
        for generation in 1..=RETAINED_LOG_FILE_COUNT {
            write(
                &rotated_log_path(&log, generation),
                &format!("g{generation}"),
            );
        }
        rotate_log_file(&log).expect("rotate");
        assert_eq!(read(&rotated_log_path(&log, 1)), "g0");
        for generation in 2..=RETAINED_LOG_FILE_COUNT {
            assert_eq!(
                read(&rotated_log_path(&log, generation)),
                format!("g{}", generation - 1)
            );
        }
        assert!(!rotated_log_path(&log, RETAINED_LOG_FILE_COUNT + 1).exists());
    }

    #[test]
    fn gaps_in_the_generations_are_skipped() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("a.log");
        write(&log, "g0");
        write(&rotated_log_path(&log, 2), "g2");
        rotate_log_file(&log).expect("rotate");
        assert_eq!(read(&rotated_log_path(&log, 1)), "g0");
        assert_eq!(read(&rotated_log_path(&log, 3)), "g2");
        assert!(!rotated_log_path(&log, 2).exists());
    }
}
