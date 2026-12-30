//! Only manufacturer publication dates. Worker release_ts can be first-seen time.
use crate::{config::RuntimeStatus, drivers::DetectedDrivers};
use chrono::NaiveDate;
use std::io::Read;

pub fn known_date(entry: &str) -> Option<&'static str> {
    match entry {
        // https://www.nvidia.com/en-us/drivers/details/289004/
        "NVIDIA 621.47" => Some("01.12.2026"),
        // https://www.amd.com/en/resources/support-articles/release-notes/rn-rad-win-26-12-1.html
        "AMD GPU 26.20.31.05" | "AMD GPU 26.12.1" => Some("16.12.2026"),
        // https://www.amd.com/en/support/downloads/drivers.html/chipsets/am5/b850.html
        "AMD Chipset 8.11.26.148" => Some("03.12.2026"),
        _ => None,
    }
}
const NV:&str="https://gfwsl.geforce.com/services_toolkit/services/com/nvidia/services/AjaxDriverService.php?func=DriverManualLookup&psid=120&pfid=929&osID=57&languageCode=1033&isWHQL=0&dch=1&sort1=0&numberOfResults=40";
const RADEON:&str="https://www.amd.com/en/support/downloads/drivers.html/graphics/radeon-rx/radeon-rx-7000-series/amd-radeon-rx-7900-xtx.html";
const CHIP: &str = "https://www.amd.com/en/support/downloads/drivers.html/chipsets/am5/x670e.html";
const INTEL: &str =
    "https://www.intel.com/content/www/us/en/download/19347/chipset-inf-utility.html";

fn date(s: &str) -> Option<String> {
    let token = s.split(['T', ' ']).next()?;
    let d = NaiveDate::parse_from_str(token, "%Y-%m-%d")
        .or_else(|_| NaiveDate::parse_from_str(token, "%m/%d/%Y"))
        .ok()?;
    Some(d.format("%d.%m.%Y").to_string())
}
fn lookup(body: &str, url: &str, version: &str) -> Option<String> {
    if url == NV {
        let data: serde_json::Value = serde_json::from_str(body).ok()?;
        let info = data["IDS"]
            .as_array()?
            .iter()
            .map(|v| &v["downloadInfo"])
            .find(|d| d["Version"] == version)?;
        return date(info["ReleaseDateTime"].as_str()?);
    }
    if url == INTEL {
        let meta = body
            .split_once("\"softwareVersion\"")?
            .1
            .trim_start()
            .strip_prefix(':')?
            .trim_start();
        if !meta.starts_with(&format!("\"{version}\"")) {
            return None;
        }
        let object = body.split('}').find(|s| {
            s.contains("\"softwareVersion\"")
                && s.contains("\"datePublished\"")
                && s.contains(&format!("\"{version}\""))
        })?;
        return date(
            object
                .split_once("\"datePublished\"")?
                .1
                .split('"')
                .nth(1)?,
        );
    }
    let mut inside = false;
    let visible: String = body
        .chars()
        .map(|c| match c {
            '<' => {
                inside = true;
                ' '
            }
            '>' => {
                inside = false;
                ' '
            }
            _ if inside => ' ',
            _ => c,
        })
        .collect();
    let text = visible.split_whitespace().collect::<Vec<_>>().join(" ");
    let product = if url == RADEON {
        "Adrenalin"
    } else {
        "AMD Chipset Drivers Revision Number"
    };
    let after = text.split_once(&format!("{product} {version} "))?.1;
    let block = after.split("Download").next()?;
    if block.len() > 220 {
        return None;
    }
    date(block.split_once("Release Date ")?.1)
}

pub fn update(status: &mut RuntimeStatus, det: &DetectedDrivers, fetch: bool) {
    let entries = status
        .detected_drivers
        .split('·')
        .map(str::trim)
        .collect::<Vec<_>>();
    status
        .driver_dates
        .retain(|key, _| entries.contains(&key.as_str()));
    for entry in entries {
        if known_date(entry).is_some() || !fetch || status.driver_dates.contains_key(entry) {
            continue;
        }
        let Some((name, version)) = entry.rsplit_once(' ') else {
            continue;
        };
        let (url, v) = match name {
            "NVIDIA" => (NV, version),
            "AMD GPU" => (RADEON, det.amd_package.as_deref().unwrap_or(version)),
            "AMD Chipset" => (CHIP, version),
            "Intel Chipset" => (INTEL, version),
            _ => continue,
        };
        let Ok(response) = crate::network::build_http_agent(2, 3).get(url).call() else {
            continue;
        };
        let mut body = String::new();
        if response
            .into_reader()
            .take(3_000_000)
            .read_to_string(&mut body)
            .is_ok()
        {
            if let Some(day) = lookup(&body, url, v) {
                status.driver_dates.insert(entry.into(), day);
            }
        }
    }
}

#[test]
fn exact_release_only() {
    let html="Adrenalin 27.2.10 Release Date 2027-03-02 Download <b>Adrenalin 27.2.1</b> File Size 1 GB Release Date 2027-02-15 Download";
    assert_eq!(
        lookup(html, RADEON, "27.2.1").as_deref(),
        Some("15.02.2027")
    );
    assert_eq!(lookup(html, RADEON, "27.2"), None);
    assert_eq!(
        lookup(
            "Adrenalin 27.2.1 Download Other Release Date 2026-02-01",
            RADEON,
            "27.2.1"
        ),
        None
    );
    assert_eq!(lookup(r#"{"IDS":[{"downloadInfo":{"Version":"500.01","ReleaseDateTime":"2024-01-03T10:30:00"}}]}"#,NV,"500.01").as_deref(),Some("03.01.2024"));
    assert_eq!(
        lookup(
            "AMD Chipset Drivers Revision Number 1.2.3.4 Release Date 2022-04-05",
            CHIP,
            "1.2.3.4"
        )
        .as_deref(),
        Some("05.04.2022")
    );
}
