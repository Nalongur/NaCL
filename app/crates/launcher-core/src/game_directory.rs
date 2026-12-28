//! Read-only discovery of version profiles in a Minecraft game root.
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryReport {
    pub root: PathBuf,
    pub versions: Vec<DiscoveredVersion>,
    pub issues: Vec<DiscoveryIssue>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredVersion {
    pub version_directory: String,
    pub metadata_id: String,
    pub loader: String,
    pub loader_version: Option<String>,
    pub game_version: Option<String>,
    pub recommended_game_directory: Option<GameDirectoryChoice>,
    pub inherits_from: Option<String>,
    pub client_path: Option<PathBuf>,
    pub issues: Vec<String>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryIssue {
    pub entry: String,
    pub message: String,
}

fn safe_component(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.ends_with(['.', ' '])
        && !name
            .chars()
            .any(|c| c.is_control() || "<>:\\/\"|?*!;".contains(c))
        && !matches!(
            name.split('.')
                .next()
                .unwrap_or_default()
                .to_ascii_uppercase()
                .as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
}

fn regular_inside(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let metadata =
        std::fs::symlink_metadata(path).map_err(|e| format!("无法读取 {}: {e}", path.display()))?;
    if !metadata.file_type().is_file() {
        return Err(format!("不是普通文件: {}", path.display()));
    }
    let canonical = path.canonicalize().map_err(|e| e.to_string())?;
    if !canonical.starts_with(root) {
        return Err(format!("路径超出游戏目录: {}", path.display()));
    }
    Ok(canonical)
}
fn version_dir(root: &Path, name: &str) -> Result<PathBuf, String> {
    if !safe_component(name) {
        return Err("版本目录名不安全".into());
    }
    let versions = root.join("versions");
    let metadata =
        std::fs::symlink_metadata(&versions).map_err(|e| format!("无法读取 versions: {e}"))?;
    if !metadata.file_type().is_dir() {
        return Err("versions 不是普通目录".into());
    }
    let path = versions.join(name);
    let metadata =
        std::fs::symlink_metadata(&path).map_err(|e| format!("无法读取版本目录: {e}"))?;
    if !metadata.file_type().is_dir() {
        return Err("版本目录不是普通目录".into());
    }
    let canonical = path.canonicalize().map_err(|e| e.to_string())?;
    if canonical.parent() != Some(versions.as_path()) {
        return Err("版本目录路径不安全".into());
    }
    Ok(canonical)
}
fn read_profile(root: &Path, name: &str) -> Result<serde_json::Value, String> {
    let dir = version_dir(root, name)?;
    let path = regular_inside(root, &dir.join(format!("{name}.json")))?;
    read_profile_file(&path)
}

pub(crate) fn read_profile_file(path: &Path) -> Result<serde_json::Value, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(8 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 8 * 1024 * 1024 {
        return Err("版本元数据过大".into());
    }
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("版本元数据无效: {e}"))?;
    if !value.is_object()
        || value
            .get("id")
            .and_then(|v| v.as_str())
            .is_none_or(str::is_empty)
    {
        return Err("版本元数据缺少 id".into());
    }
    Ok(value)
}
fn library_names(value: &serde_json::Value) -> impl Iterator<Item = &str> {
    value["libraries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|lib| lib["name"].as_str())
}

fn identify_loader(value: &serde_json::Value) -> (&'static str, Option<String>) {
    // Modern NeoForge profiles may only declare their version in the game arguments.
    if let Some(version) = value["arguments"]["game"].as_array().and_then(|args| {
        args.windows(2)
            .find(|pair| pair[0] == "--fml.neoForgeVersion")?[1]
            .as_str()
            .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
    }) {
        return ("neoforge", Some(version.to_owned()));
    }
    let main = value["mainClass"].as_str().unwrap_or_default();
    let uses = |group: &str| {
        let matches = |name: &str| {
            name.strip_prefix(group)
                .is_some_and(|s| s.starts_with(['.', ':']))
        };
        matches(main) || library_names(value).any(matches)
    };
    let loader = if uses("net.neoforged") {
        "neoforge"
    } else if uses("net.minecraftforge") {
        "forge"
    } else if uses("org.quiltmc") {
        "quilt"
    } else if uses("net.fabricmc") {
        "fabric"
    } else if value.get("inheritsFrom").is_some() {
        "unknown"
    } else if main == "net.minecraft.client.main.Main" {
        "vanilla"
    } else {
        "unknown"
    };
    (loader, loader_version(value, loader))
}

fn pcl_directory_hint(root: &Path, version_dir: &Path) -> Option<GameDirectoryChoice> {
    let pcl = version_dir.join("PCL");
    if !std::fs::symlink_metadata(&pcl).ok()?.file_type().is_dir() {
        return None;
    }
    let path = regular_inside(root, &pcl.join("Setup.ini")).ok()?;
    let metadata = std::fs::metadata(&path).ok()?;
    if metadata.len() > 1_048_576 {
        return None;
    }
    let data = std::fs::read_to_string(path).ok()?;
    let mut v2 = Vec::new();
    let mut v1 = Vec::new();
    for line in data.lines() {
        let Some((key, value)) = line.split_once(':').or_else(|| line.split_once('=')) else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("VersionArgumentIndieV2") {
            v2.push(value.trim());
        }
        if key.trim().eq_ignore_ascii_case("VersionArgumentIndie") {
            v1.push(value.trim());
        }
    }
    if v2.len() == 1 {
        return match v2[0].to_ascii_lowercase().as_str() {
            "true" => Some(GameDirectoryChoice::Version),
            "false" => Some(GameDirectoryChoice::Root),
            _ => None,
        };
    }
    if !v2.is_empty() || v1.len() != 1 {
        return None;
    }
    match v1[0] {
        "1" => Some(GameDirectoryChoice::Version),
        "2" => Some(GameDirectoryChoice::Root),
        _ => None,
    }
}
fn client_version(root: &Path, name: &str) -> Option<String> {
    use std::io::Read;
    let dir = version_dir(root, name).ok()?;
    let path = regular_inside(root, &dir.join(format!("{name}.jar"))).ok()?;
    let mut jar = zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok()?;
    let entry = jar.by_name("version.json").ok()?;
    let metadata: serde_json::Value = serde_json::from_reader(entry.take(64 * 1024)).ok()?;
    metadata["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

fn discovered_game_version(
    root: &Path,
    name: &str,
    mut value: serde_json::Value,
) -> Result<String, String> {
    let mut next = name.to_owned();
    let mut seen = std::collections::HashSet::new();
    loop {
        if seen.len() >= 32 || !seen.insert(next.to_ascii_lowercase()) {
            return Err("版本继承循环或层数过多".into());
        }
        match value.get("inheritsFrom") {
            None => {
                let id = value["id"].as_str().unwrap_or_default();
                // A flattened profile can use the instance name as its id.
                if !id.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
                    let jar = value["jar"].as_str().unwrap_or(&next);
                    if let Some(version) = client_version(root, jar) {
                        return Ok(version);
                    }
                }
                return Ok(id.to_owned());
            }
            Some(parent) => {
                next = parent
                    .as_str()
                    .filter(|v| safe_component(v))
                    .ok_or("父版本名称不安全")?
                    .to_owned();
                value = read_profile(root, &next)?;
            }
        }
    }
}
fn loader_version(value: &serde_json::Value, loader: &str) -> Option<String> {
    let prefix = match loader {
        "fabric" => "net.fabricmc:fabric-loader:",
        "quilt" => "org.quiltmc:quilt-loader:",
        "forge" => "net.minecraftforge:forge:",
        "neoforge" => "net.neoforged:neoforge:",
        _ => return None,
    };
    library_names(value)
        .find_map(|name| name.strip_prefix(prefix))?
        .split([':', '@'])
        .next()
        .map(str::to_owned)
}
pub fn discover(root: &Path) -> Result<DiscoveryReport, String> {
    let root = root
        .canonicalize()
        .map_err(|e| format!("无法读取游戏目录: {e}"))?;
    let versions_dir = root.join("versions");
    if !std::fs::symlink_metadata(&versions_dir).is_ok_and(|m| m.file_type().is_dir()) {
        return Err("versions 目录不存在或不是普通目录".into());
    }
    let mut report = DiscoveryReport {
        root: root.clone(),
        versions: Vec::new(),
        issues: Vec::new(),
    };
    let entries =
        std::fs::read_dir(&versions_dir).map_err(|e| format!("无法读取 versions 目录: {e}"))?;
    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                report.issues.push(DiscoveryIssue {
                    entry: "?".into(),
                    message: e.to_string(),
                });
                continue;
            }
        };
        let name = match entry.file_name().into_string() {
            Ok(n) => n,
            Err(_) => {
                report.issues.push(DiscoveryIssue {
                    entry: "?".into(),
                    message: "版本目录名称不是有效 Unicode".into(),
                });
                continue;
            }
        };
        let file_type = match entry.file_type() {
            Ok(t) => t,
            Err(e) => {
                report.issues.push(DiscoveryIssue {
                    entry: name,
                    message: e.to_string(),
                });
                continue;
            }
        };
        if !file_type.is_dir() {
            if file_type.is_symlink() {
                report.issues.push(DiscoveryIssue {
                    entry: name,
                    message: "不支持链接版本目录".into(),
                });
            }
            continue;
        }
        let json = match read_profile(&root, &name) {
            Ok(v) => v,
            Err(message) => {
                report.issues.push(DiscoveryIssue {
                    entry: name,
                    message,
                });
                continue;
            }
        };
        let mut issues = Vec::new();
        let inherits_from = json
            .get("inheritsFrom")
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        let (loader, loader_version) = identify_loader(&json);
        if loader == "unknown" {
            issues.push("无法确定加载器或版本布局".into());
        }
        let metadata_id = json["id"].as_str().unwrap_or_default().to_owned();
        let has_jar = json.get("jar").is_some();
        let game_version = match discovered_game_version(&root, &name, json) {
            Ok(v) => Some(v),
            Err(e) => {
                issues.push(format!("无法解析基础版本: {e}"));
                None
            }
        };
        let recommended_game_directory = pcl_directory_hint(&root, &entry.path());
        if recommended_game_directory.is_none() {
            issues.push("无法确认原启动器的游戏目录，请选择根目录或版本目录".into());
        }
        let jar = entry.path().join(format!("{name}.jar"));
        let client_path = regular_inside(&root, &jar).ok();
        if client_path.is_none() && inherits_from.is_none() && !has_jar {
            issues.push("客户端 jar 缺失或不安全".into());
        }
        report.versions.push(DiscoveredVersion {
            version_directory: name,
            metadata_id,
            loader: loader.into(),
            loader_version,
            game_version,
            recommended_game_directory,
            inherits_from,
            client_path,
            issues,
        });
    }
    report.versions.sort_by(|a, b| {
        a.version_directory
            .to_lowercase()
            .cmp(&b.version_directory.to_lowercase())
    });
    Ok(report)
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GameDirectoryChoice {
    Root,
    #[default]
    Version,
}
#[derive(Debug)]
pub struct ResolvedProfile {
    pub metadata: serde_json::Value,
    pub client_path: PathBuf,
    pub game_directory: PathBuf,
}

fn library_identity(library: &serde_json::Value) -> Result<String, String> {
    let name = library
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or("库缺少 Maven 坐标")?;
    let coordinate = name
        .split_once('@')
        .map_or(name, |(coordinate, _)| coordinate);
    let parts: Vec<_> = coordinate.split(':').collect();
    if !(3..=4).contains(&parts.len()) || parts.iter().any(|p| p.is_empty()) {
        return Err(format!("不支持库坐标: {name}"));
    }
    Ok(format!(
        "{}:{}:{}",
        parts[0],
        parts[1],
        parts.get(3).copied().unwrap_or("")
    ))
}
fn maven_path(name: &str) -> Result<String, String> {
    let (coordinate, ext) = name.split_once('@').unwrap_or((name, "jar"));
    let p: Vec<_> = coordinate.split(':').collect();
    if !(3..=4).contains(&p.len())
        || ext.is_empty()
        || !ext.chars().all(|c| c.is_ascii_alphanumeric())
        || p.iter().any(|s| {
            s.is_empty()
                || !s
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-+".contains(c))
                || *s == "."
                || *s == ".."
        })
        || p[0].split('.').any(|part| part.is_empty() || part == "..")
    {
        return Err(format!("不安全的库坐标: {name}"));
    }
    let classifier = p.get(3).map(|c| format!("-{c}")).unwrap_or_default();
    Ok(format!(
        "{}/{}/{}/{}-{}{}.{}",
        p[0].replace('.', "/"),
        p[1],
        p[2],
        p[1],
        p[2],
        classifier,
        ext
    ))
}
fn merge_profile(base: &mut serde_json::Value, child: serde_json::Value) -> Result<(), String> {
    let child = child.as_object().ok_or("版本元数据不是对象")?;
    let base = base.as_object_mut().ok_or("版本元数据不是对象")?;
    for (key, value) in child {
        if key == "libraries" {
            let mut libs = base.remove(key).unwrap_or_else(|| serde_json::json!([]));
            let target = libs.as_array_mut().ok_or("父版本 libraries 格式无效")?;
            let additions = value.as_array().ok_or("版本 libraries 格式无效")?;
            let replaced = additions.iter().map(library_identity)
                .collect::<Result<std::collections::HashSet<_>, _>>()?;
            // A single layer may specify several platform variants of the same library.
            // Only inherited entries participate in replacement.
            let inherited = std::mem::take(target);
            for lib in inherited {
                if !replaced.contains(&library_identity(&lib)?) {
                    target.push(lib);
                }
            }
            target.extend(additions.iter().cloned());
            base.insert(key.clone(), libs);
        } else if key == "arguments" {
            let mut args = base.remove(key).unwrap_or_else(|| serde_json::json!({}));
            let target = args.as_object_mut().ok_or("父版本 arguments 格式无效")?;
            for (name, values) in value.as_object().ok_or("版本 arguments 格式无效")? {
                let entry = target
                    .entry(name.clone())
                    .or_insert_with(|| serde_json::json!([]));
                let array = entry.as_array_mut().ok_or("父版本参数格式无效")?;
                array.extend(values.as_array().ok_or("版本参数格式无效")?.iter().cloned());
            }
            base.insert(key.clone(), args);
        } else if key != "inheritsFrom" {
            base.insert(key.clone(), value.clone());
        }
    }
    Ok(())
}

/// Resolve inheritance and the client jar without modifying the selected game root.
/// The caller must choose the game working directory explicitly.
pub fn resolve_profile(
    root: &Path,
    version: &str,
    choice: GameDirectoryChoice,
) -> Result<ResolvedProfile, String> {
    let root = root
        .canonicalize()
        .map_err(|e| format!("无法读取游戏目录: {e}"))?;
    let selected_dir = version_dir(&root, version)?;
    let mut chain = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut next = version.to_owned();
    loop {
        if chain.len() >= 32 || !seen.insert(next.to_ascii_lowercase()) {
            return Err("版本继承循环或层数过多".into());
        }
        let value = read_profile(&root, &next)?;
        let parent = match value.get("inheritsFrom") {
            None => None,
            Some(v) => Some(
                v.as_str()
                    .filter(|s| safe_component(s))
                    .ok_or("父版本名称不安全")?
                    .to_owned(),
            ),
        };
        chain.push((next, value));
        match parent {
            Some(p) => next = p,
            None => break,
        }
    }
    let mut client = None;
    for (name, value) in &chain {
        if let Some(jar) = value.get("jar") {
            let jar = jar
                .as_str()
                .filter(|s| safe_component(s))
                .ok_or("客户端 jar 名称不安全")?;
            let path = version_dir(&root, jar)?.join(format!("{jar}.jar"));
            client = Some(regular_inside(&root, &path)?);
            break;
        }
        let path = version_dir(&root, name)?.join(format!("{name}.jar"));
        match regular_inside(&root, &path) {
            Ok(path) => {
                client = Some(path);
                break;
            }
            Err(_) if !path.exists() => {}
            Err(e) => return Err(e),
        }
    }
    let client_path = client.ok_or("客户端 jar 缺失")?;
    let mut merged = serde_json::json!({});
    for (_, value) in chain.into_iter().rev() {
        merge_profile(&mut merged, value)?;
    }
    if merged
        .get("mainClass")
        .and_then(|v| v.as_str())
        .is_none_or(str::is_empty)
    {
        return Err("版本元数据缺少 mainClass".into());
    }
    if merged
        .pointer("/assetIndex/id")
        .and_then(|v| v.as_str())
        .is_none_or(str::is_empty)
    {
        return Err("版本元数据缺少 assetIndex.id".into());
    }
    if merged.get("arguments").is_none()
        && merged
            .get("minecraftArguments")
            .and_then(|v| v.as_str())
            .is_none_or(str::is_empty)
    {
        return Err("版本元数据缺少启动参数".into());
    }
    if let Some(libraries) = merged.get_mut("libraries") {
        for lib in libraries.as_array_mut().ok_or("libraries 格式无效")? {
            let name = lib
                .get("name")
                .and_then(|v| v.as_str())
                .ok_or("库缺少坐标")?
                .to_owned();
            if lib.get("downloads").is_none() {
                let path = maven_path(&name)?;
                lib.as_object_mut().ok_or("库格式无效")?.insert(
                    "downloads".into(),
                    serde_json::json!({"artifact":{"path":path}}),
                );
            }
        }
    }
    let game_directory = match choice {
        GameDirectoryChoice::Root => root,
        GameDirectoryChoice::Version => selected_dir,
    };
    Ok(ResolvedProfile {
        metadata: merged,
        client_path,
        game_directory,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_same_layer_platform_variants_when_replacing_inherited_library() {
        use serde_json::json;

        let variants = json!([
            {"name": "org.lwjgl.lwjgl:lwjgl:2.9.4-nightly-20150209",
             "rules": [{"action": "allow"}, {"action": "disallow", "os": {"name": "osx"}}]},
            {"name": "org.lwjgl.lwjgl:lwjgl:2.9.2-nightly-20140822",
             "rules": [{"action": "allow", "os": {"name": "osx"}}]}
        ]);
        let layer = json!({"libraries": variants});
        let mut root = json!({});
        merge_profile(&mut root, layer.clone()).unwrap();
        assert_eq!(root["libraries"], variants);

        let mut inherited = json!({"libraries": [{"name": "org.lwjgl.lwjgl:lwjgl:2.8.5"}]});
        merge_profile(&mut inherited, layer).unwrap();
        assert_eq!(inherited["libraries"], variants);
    }

    #[test]
    fn child_replaces_same_classifier_even_when_packaging_differs() {
        let root = tempfile::tempdir().unwrap();
        for name in ["base", "child"] {
            std::fs::create_dir_all(root.path().join("versions").join(name)).unwrap();
        }
        std::fs::write(root.path().join("versions/base/base.json"), r#"{"id":"base","mainClass":"Main","assetIndex":{"id":"x"},"arguments":{"game":[]},"libraries":[{"name":"org.x:lib:1:native@zip"}]}"#).unwrap();
        std::fs::write(root.path().join("versions/base/base.jar"), b"fixture").unwrap();
        std::fs::write(
            root.path().join("versions/child/child.json"),
            r#"{"id":"child","inheritsFrom":"base","libraries":[{"name":"org.x:lib:2:native"}]}"#,
        )
        .unwrap();
        let profile = resolve_profile(root.path(), "child", GameDirectoryChoice::Root).unwrap();
        let libs = profile.metadata["libraries"].as_array().unwrap();
        assert_eq!(libs.len(), 1);
        assert_eq!(libs[0]["name"], "org.x:lib:2:native");
    }
    #[test]
    fn rejects_parent_path_traversal_and_cycles() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("versions/a");
        std::fs::create_dir_all(&dir).unwrap();
        for parent in ["../outside", "a"] {
            std::fs::write(
                dir.join("a.json"),
                format!(r#"{{"id":"a","inheritsFrom":"{parent}"}}"#),
            )
            .unwrap();
            assert!(resolve_profile(root.path(), "a", GameDirectoryChoice::Root).is_err());
        }
    }
    #[test]
    fn resolves_explicit_client_jar_from_another_version() {
        let root = tempfile::tempdir().unwrap();
        for name in ["base", "custom"] {
            std::fs::create_dir_all(root.path().join("versions").join(name)).unwrap();
        }
        std::fs::write(root.path().join("versions/base/base.jar"), b"fixture").unwrap();
        std::fs::write(root.path().join("versions/custom/custom.json"), r#"{"id":"custom","jar":"base","mainClass":"Main","assetIndex":{"id":"x"},"arguments":{"game":[]},"libraries":[]}"#).unwrap();
        let profile = resolve_profile(root.path(), "custom", GameDirectoryChoice::Version).unwrap();
        assert_eq!(
            profile.client_path,
            root.path()
                .join("versions/base/base.jar")
                .canonicalize()
                .unwrap()
        );
        assert_eq!(
            profile.game_directory,
            root.path().join("versions/custom").canonicalize().unwrap()
        );
    }
    #[test]
    fn rejects_incomplete_resolved_metadata() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("versions/incomplete");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("incomplete.json"), r#"{"id":"incomplete"}"#).unwrap();
        std::fs::write(dir.join("incomplete.jar"), b"fixture").unwrap();
        assert!(resolve_profile(root.path(), "incomplete", GameDirectoryChoice::Root).is_err());
    }
    #[test]
    fn replaces_library_version_and_synthesizes_maven_artifact() {
        let root = tempfile::tempdir().unwrap();
        for name in ["base", "child"] {
            std::fs::create_dir_all(root.path().join("versions").join(name)).unwrap();
        }
        std::fs::write(root.path().join("versions/base/base.json"), r#"{"id":"base","mainClass":"Base","assetIndex":{"id":"legacy"},"arguments":{"game":[]},"libraries":[{"name":"org.example:lib:1.0"},{"name":"org.example:lib:1.0:natives-windows"}]}"#).unwrap();
        std::fs::write(root.path().join("versions/base/base.jar"), b"fixture").unwrap();
        std::fs::write(
            root.path().join("versions/child/child.json"),
            r#"{"id":"child","inheritsFrom":"base","libraries":[{"name":"org.example:lib:2.0"}]}"#,
        )
        .unwrap();
        let resolved = resolve_profile(root.path(), "child", GameDirectoryChoice::Version).unwrap();
        let libs = resolved.metadata["libraries"].as_array().unwrap();
        assert_eq!(libs.len(), 2);
        assert_eq!(libs[0]["name"], "org.example:lib:1.0:natives-windows");
        assert_eq!(
            libs[1]["downloads"]["artifact"]["path"],
            "org/example/lib/2.0/lib-2.0.jar"
        );
    }
    #[test]
    fn detects_explicit_pcl_isolation_and_unknown_without_setting() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("versions/demo");
        std::fs::create_dir_all(dir.join("PCL")).unwrap();
        std::fs::write(
            dir.join("demo.json"),
            r#"{"id":"demo","mainClass":"net.minecraft.client.main.Main"}"#,
        )
        .unwrap();
        std::fs::write(dir.join("demo.jar"), b"fixture").unwrap();
        assert!(discover(root.path()).unwrap().versions[0]
            .recommended_game_directory
            .is_none());
        std::fs::write(dir.join("PCL/Setup.ini"), "VersionArgumentIndieV2:True\n").unwrap();
        assert!(matches!(
            discover(root.path()).unwrap().versions[0].recommended_game_directory,
            Some(GameDirectoryChoice::Version)
        ));
    }
    #[test]
    fn resolves_parent_profile_and_parent_client() {
        let root = tempfile::tempdir().unwrap();
        let versions = root.path().join("versions");
        for name in ["base", "fabric"] {
            std::fs::create_dir_all(versions.join(name)).unwrap();
        }
        std::fs::write(versions.join("base/base.json"), r#"{"id":"base","mainClass":"Base","assetIndex":{"id":"legacy"},"arguments":{"game":["base"],"jvm":[]},"libraries":[]}"#).unwrap();
        std::fs::write(versions.join("base/base.jar"), b"fixture").unwrap();
        std::fs::write(versions.join("fabric/fabric.json"), r#"{"id":"fabric","inheritsFrom":"base","mainClass":"Fabric","arguments":{"game":["child"]},"libraries":[]}"#).unwrap();
        let resolved = resolve_profile(root.path(), "fabric", GameDirectoryChoice::Root).unwrap();
        assert_eq!(resolved.metadata["mainClass"], "Fabric");
        assert_eq!(resolved.metadata["assetIndex"]["id"], "legacy");
        assert_eq!(
            resolved.metadata["arguments"]["game"],
            serde_json::json!(["base", "child"])
        );
        assert_eq!(
            resolved.client_path,
            versions.join("base/base.jar").canonicalize().unwrap()
        );
        assert_eq!(resolved.game_directory, root.path().canonicalize().unwrap());
    }
    #[test]
    fn damaged_version_does_not_hide_good_version() {
        let root = tempfile::tempdir().unwrap();
        let versions = root.path().join("versions");
        std::fs::create_dir_all(versions.join("broken")).unwrap();
        let good = versions.join("good");
        std::fs::create_dir_all(&good).unwrap();
        std::fs::write(
            good.join("good.json"),
            r#"{"id":"good","mainClass":"net.minecraft.client.main.Main"}"#,
        )
        .unwrap();
        std::fs::write(good.join("good.jar"), b"fixture").unwrap();
        let report = discover(root.path()).unwrap();
        assert_eq!(report.versions.len(), 1);
        assert_eq!(report.issues.len(), 1);
        assert_eq!(report.issues[0].entry, "broken");
    }
    #[test]
    fn finds_complete_vanilla_version() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("versions/1.20.1");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("1.20.1.json"),
            r#"{"id":"1.20.1","mainClass":"net.minecraft.client.main.Main"}"#,
        )
        .unwrap();
        std::fs::write(dir.join("1.20.1.jar"), b"fixture").unwrap();
        let report = discover(root.path()).unwrap();
        assert_eq!(report.versions.len(), 1);
        assert_eq!(report.versions[0].version_directory, "1.20.1");
        assert_eq!(report.versions[0].loader, "vanilla");
        assert!(report.versions[0]
            .issues
            .iter()
            .all(|issue| issue.contains("游戏目录")));
    }
}
