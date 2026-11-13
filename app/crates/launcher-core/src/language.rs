use std::{fs, io::{self, Write}, path::Path};

pub const DEFAULT_LANGUAGES: &[(&str, &str)] = &[
    ("zh_cn", "简体中文"), ("zh_tw", "繁體中文"), ("en_us", "English (US)"),
    ("en_gb", "English (UK)"), ("ja_jp", "日本語"), ("ko_kr", "한국어"),
    ("fr_fr", "Français"), ("de_de", "Deutsch"), ("es_es", "Español"),
    ("pt_br", "Português (Brasil)"), ("ru_ru", "Русский"),
];

pub fn validate_default_language(value: &str) -> bool {
    DEFAULT_LANGUAGES.iter().any(|(code, _)| *code == value)
}

pub fn initialize_default_language(game_dir: &Path, language: &str) -> io::Result<()> {
    if !validate_default_language(language) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "unsupported language"));
    }
    let dir_metadata = fs::symlink_metadata(game_dir)?;
    if !dir_metadata.is_dir() || is_link(&dir_metadata) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "game directory is not a regular directory"));
    }
    let path = game_dir.join("options.txt");
    let existing = match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_file() && !is_link(&metadata) => Some(fs::read(&path)?),
        Ok(_) => return Err(io::Error::new(io::ErrorKind::InvalidInput, "options.txt is not a regular file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    if existing.as_deref().is_some_and(|bytes| bytes.split(|b| *b == b'\n').any(|line| line.starts_with(b"lang:"))) {
        return Ok(());
    }
    let mut temporary = tempfile::NamedTempFile::new_in(game_dir)?;
    if let Some(bytes) = &existing {
        temporary.write_all(bytes)?;
        if !bytes.is_empty() && !bytes.ends_with(b"\n") { temporary.write_all(b"\n")?; }
    }
    writeln!(temporary, "lang:{language}")?;
    temporary.as_file().sync_all()?;
    if existing.is_some() {
        temporary.persist(&path).map_err(|error| error.error)?;
    } else {
        temporary.persist_noclobber(&path).map_err(|error| error.error)?;
    }
    Ok(())
}

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    { use std::os::windows::fs::MetadataExt; metadata.file_attributes() & 0x400 != 0 }
    #[cfg(not(windows))]
    { metadata.file_type().is_symlink() }
}

#[cfg(test)]
mod tests {
    use super::initialize_default_language;
    #[test]
    fn initializes_missing_options_with_chosen_language() {
        let dir = tempfile::tempdir().unwrap();
        initialize_default_language(dir.path(), "zh_cn").unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("options.txt")).unwrap(), "lang:zh_cn\n");
    }

    #[test]
    fn preserves_an_existing_language_and_player_options() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("options.txt");
        std::fs::write(&path, b"gamma:0.5\r\nlang:ja_jp\r\n").unwrap();
        initialize_default_language(dir.path(), "zh_cn").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"gamma:0.5\r\nlang:ja_jp\r\n");
    }

    #[test]
    fn adds_language_without_removing_other_options() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("options.txt");
        std::fs::write(&path, b"gamma:0.5").unwrap();
        initialize_default_language(dir.path(), "ja_jp").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"gamma:0.5\nlang:ja_jp\n");
    }

    #[test]
    fn rejects_unrecognized_or_injected_language() {
        let dir = tempfile::tempdir().unwrap();
        assert!(initialize_default_language(dir.path(), "zh_cn\nfoo:bar").is_err());
        assert!(!dir.path().join("options.txt").exists());
    }

    #[test]
    fn refuses_directory_as_options_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("options.txt")).unwrap();
        assert!(initialize_default_language(dir.path(), "zh_cn").is_err());
        assert!(dir.path().join("options.txt").is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlink_options_file() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        std::fs::write(&target, b"lang:ja_jp\n").unwrap();
        std::os::unix::fs::symlink(&target, dir.path().join("options.txt")).unwrap();
        assert!(initialize_default_language(dir.path(), "zh_cn").is_err());
        assert_eq!(std::fs::read(target).unwrap(), b"lang:ja_jp\n");
    }
}
