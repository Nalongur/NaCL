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

/// Read only a regular, bounded index contained in the selected assets directory.
pub(crate) fn read_language_asset_index(assets_dir: &Path, metadata: &Path) -> Option<String> {
    let metadata_info = fs::symlink_metadata(metadata).ok()?;
    if !metadata_info.is_file() || is_link(&metadata_info) || metadata_info.len() > 8 * 1024 * 1024 { return None; }
    let value: serde_json::Value = serde_json::from_slice(&fs::read(metadata).ok()?).ok()?;
    let id = value.pointer("/assetIndex/id")?.as_str()?;
    if id.is_empty() || id == "." || id == ".." || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) { return None; }
    let index_dir = assets_dir.join("indexes");
    let path = index_dir.join(format!("{id}.json"));
    let info = fs::symlink_metadata(&path).ok()?;
    if !info.is_file() || is_link(&info) || info.len() > 32 * 1024 * 1024 { return None; }
    let asset_root = fs::canonicalize(assets_dir).ok()?;
    let canonical_dir = fs::canonicalize(&index_dir).ok()?;
    let canonical_path = fs::canonicalize(&path).ok()?;
    if !canonical_dir.starts_with(&asset_root) || canonical_path.parent() != Some(canonical_dir.as_path()) { return None; }
    fs::read_to_string(canonical_path).ok()
}

pub fn initialize_default_language(game_dir: &Path, language: &str) -> io::Result<()> {
    if !validate_default_language(language) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "unsupported language"));
    }
    write_default_language(game_dir, language)
}

fn write_default_language(game_dir: &Path, language: &str) -> io::Result<()> {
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

pub fn initialize_default_language_for_version(game_dir: &Path, language: &str, version: &str, asset_index: Option<&str>) -> io::Result<()> {
    if !validate_default_language(language) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "unsupported language"));
    }
    let index_style = asset_index.and_then(|text| {
        let json: serde_json::Value = serde_json::from_str(text).ok()?;
        let keys = json.get("objects")?.as_object()?.keys();
        let mut upper = false;
        let mut lower = false;
        for key in keys {
            let Some(name) = key.strip_prefix("minecraft/lang/") else { continue };
            let Some(code) = name.strip_suffix(".lang").or_else(|| name.strip_suffix(".json")) else { continue };
            let bytes = code.as_bytes();
            if bytes.len() != 5 || bytes[2] != b'_' || !bytes[..2].iter().all(u8::is_ascii_lowercase) { continue; }
            upper |= bytes[3..].iter().all(u8::is_ascii_uppercase);
            lower |= bytes[3..].iter().all(u8::is_ascii_lowercase);
        }
        match (upper, lower) { (true, false) => Some(true), (false, true) => Some(false), _ => None }
    });
    let release_style = || {
        let parts: Vec<_> = version.split('.').collect();
        if !(2..=3).contains(&parts.len()) || parts.iter().any(|part| part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit())) { return false; }
        let major = parts[0].parse::<u32>().ok();
        let minor = parts[1].parse::<u32>().ok();
        matches!((major, minor), (Some(1), Some(0..=10)))
    };
    let value = if index_style.unwrap_or_else(release_style) {
        let (lang, region) = language.split_once('_').expect("validated language code");
        format!("{lang}_{}", region.to_ascii_uppercase())
    } else { language.to_owned() };
    write_default_language(game_dir, &value)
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
    fn release_110_uses_uppercase_region_code() {
        let dir = tempfile::tempdir().unwrap();
        super::initialize_default_language_for_version(dir.path(), "zh_cn", "1.10.2", None).unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("options.txt")).unwrap(), "lang:zh_CN\n");
    }
    #[test]
    fn release_111_uses_lowercase_region_code() {
        let dir = tempfile::tempdir().unwrap();
        super::initialize_default_language_for_version(dir.path(), "zh_cn", "1.11", None).unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("options.txt")).unwrap(), "lang:zh_cn\n");
    }
    #[test]
    fn asset_index_selects_case_for_snapshots_and_existing_language_is_untouched() {
        let old = tempfile::tempdir().unwrap();
        let index = r#"{"objects":{"minecraft/lang/zh_CN.lang":{},"minecraft/lang/ja_JP.lang":{}}}"#;
        super::initialize_default_language_for_version(old.path(), "en_us", "16w20a", Some(index)).unwrap();
        assert_eq!(std::fs::read_to_string(old.path().join("options.txt")).unwrap(), "lang:en_US\n");
        let current = tempfile::tempdir().unwrap();
        let index = r#"{"objects":{"minecraft/lang/zh_cn.lang":{}}}"#;
        super::initialize_default_language_for_version(current.path(), "zh_cn", "16w32a", Some(index)).unwrap();
        assert_eq!(std::fs::read_to_string(current.path().join("options.txt")).unwrap(), "lang:zh_cn\n");
        std::fs::write(current.path().join("options.txt"), b"lang:ja_JP\r\ngamma:0.5\r\n").unwrap();
        super::initialize_default_language_for_version(current.path(), "zh_cn", "1.21.1", Some(index)).unwrap();
        assert_eq!(std::fs::read(current.path().join("options.txt")).unwrap(), b"lang:ja_JP\r\ngamma:0.5\r\n");
    }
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
