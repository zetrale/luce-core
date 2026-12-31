use serde::Deserialize;
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub latest_version: String,
    pub release_notes: String,
}

#[derive(Deserialize, Debug)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
}

fn parse_ver_parts(v: &str) -> Vec<u64> {
    v.trim()
        .trim_start_matches('v')
        .trim_start_matches('V')
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<u64>().ok())
        .collect()
}

fn is_newer_version(remote: &str, current: &str) -> bool {
    let r = parse_ver_parts(remote);
    let c = parse_ver_parts(current);
    if r.is_empty() || c.is_empty() {
        return false;
    }
    let max_len = r.len().max(c.len());
    for i in 0..max_len {
        let rv = *r.get(i).unwrap_or(&0);
        let cv = *c.get(i).unwrap_or(&0);
        if rv > cv {
            return true;
        }
        if rv < cv {
            return false;
        }
    }
    false
}

pub fn check_github_update() -> Result<Option<UpdateInfo>, String> {
    let url = "https://api.github.com/repos/zetrale/luce-core/releases/latest";
    let resp = ureq::get(url)
        .set("User-Agent", "Luce-Core-Updater")
        .set("Accept", "application/vnd.github+json")
        .timeout(std::time::Duration::from_secs(15))
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(404, _) => {
                "Релиз недоступен. Проверьте доступ к репозиторию в браузере.".to_string()
            }
            _ => e.to_string(),
        })?;

    let release: GithubRelease = resp.into_json().map_err(|e| e.to_string())?;
    let clean_latest = release
        .tag_name
        .trim()
        .trim_start_matches('v')
        .trim_start_matches('V')
        .to_string();

    if clean_latest.split('.').any(|s| s.parse::<u64>().is_err()) {
        return Err("Некорректная версия релиза".into());
    }
    if !is_newer_version(&clean_latest, CURRENT_VERSION) {
        return Ok(None);
    }
    Ok(Some(UpdateInfo {
        latest_version: clean_latest,
        release_notes: release.body.unwrap_or_default().trim().into(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_tags() {
        assert!(!is_newer_version("v1.2", "1.2.0"));
        assert!(is_newer_version("v1.2.1", "1.2"));
    }
    #[test]
    fn accepts_null_body() {
        assert!(
            serde_json::from_str::<GithubRelease>(r#"{"tag_name":"v1.2","body":null}"#).is_ok()
        );
    }
}
