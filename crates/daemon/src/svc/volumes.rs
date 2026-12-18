//! The volumes sbx keeps under a sandbox name (sbx 0.56): listed, and
//! removed when a person asks. On this machine only: sbx stores them on its
//! own host, and `--sandbox` names a local sandbox.
//!
//! A volume outlives its sandbox and is reattached to one created under the
//! same name, so nothing here runs on its own: no bring-up, removal or
//! recreation removes a volume. A removal is asked by a screen after its own
//! confirmation, and only once the sandbox is gone, which is also sbx's
//! rule. The names are sbx's text ([`sbxw_core::volumes`]).

use crate::app::App;
use sbxw_core::{volumes, SandboxName, SandboxRef};
use serde::Serialize;

/// The volumes of one sandbox name.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct SandboxVolumes {
    pub sandbox: String,
    /// sbx lists a sandbox of that name now: its volumes cannot be removed.
    pub exists: bool,
    /// The paths sbxw's own volumes kit for the name asks storage for.
    pub declared: Vec<String>,
    /// The names `sbx volume ls -q --sandbox` prints.
    pub volumes: Vec<String>,
    /// sbx's words when it could not list this name's volumes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct VolumesView {
    pub supported: bool,
    /// Why not, when `supported` is false.
    pub why: Option<String>,
    pub sandboxes: Vec<SandboxVolumes>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Removed {
    /// The asked names sbx no longer lists.
    pub removed: Vec<String>,
    /// sbxw's volumes kit for the name was deleted: no volume is left.
    pub kit_removed: bool,
}

/// A removal or a listing that did not happen.
#[derive(Debug)]
pub enum VolumesError {
    /// The request is refused, in words for the person; sbx removed nothing.
    Refused(String),
    /// sbx failed, in its own words.
    Sbx(anyhow::Error),
}

impl From<anyhow::Error> for VolumesError {
    fn from(e: anyhow::Error) -> Self {
        Self::Sbx(e)
    }
}

pub const LOCAL_ONLY: &str = "Volumes are listed and removed on this machine only";
pub const NO_NAME: &str = "Name at least one volume to remove";

impl App {
    /// Why this machine's sbx has no `sbx volume`, from the version the
    /// daemon read at its start: no call is made for it.
    fn volumes_unsupported(&self) -> Option<String> {
        volumes::unsupported(self.versions.sbx.as_deref().and_then(sbxw_sbx::parse_version))
    }

    /// Every sandbox name that may have volumes, with what sbx lists for
    /// it: the names sbxw wrote a volumes kit for (a removed sandbox's
    /// included) and the existing sandboxes whose recorded config asks for
    /// volumes. One `sbx ls`, then one `sbx volume ls` per name, side by
    /// side. A name with no volume and no sandbox is left out.
    pub async fn volumes(&self) -> anyhow::Result<VolumesView> {
        if let Some(why) = self.volumes_unsupported() {
            return Ok(VolumesView { supported: false, why: Some(why), sandboxes: vec![] });
        }
        // Not `Sbx::ls`: a listing that failed is not "no sandbox exists".
        let existing: Vec<String> = crate::svc::sandboxes::list_strict(&self.sbx).await?.into_iter().map(|s| s.name).collect();
        let mut names = self.store.volumes_kit_names();
        for n in existing.iter().filter_map(|n| SandboxName::parse(n).ok()) {
            let asks = self.store.get(&n).config_snapshot.is_some_and(|c| !c.volumes.is_empty());
            if asks && !names.contains(&n) {
                names.push(n);
            }
        }
        names.sort();
        let listed = futures_util::future::join_all(names.iter().map(|n| self.sbx.volume_ls(n))).await;
        let sandboxes = names
            .iter()
            .zip(listed)
            .map(|(n, raw)| {
                let (volumes, error) = match raw {
                    Ok(raw) => (volumes::parse_names(&raw), None),
                    Err(e) => (vec![], Some(sbxw_sbx::sbx_said(&e))),
                };
                SandboxVolumes { sandbox: n.to_string(), exists: existing.iter().any(|e| e == n.as_str()), declared: self.store.volumes_kit_paths(n), volumes, error }
            })
            .filter(|v| v.exists || !v.volumes.is_empty() || v.error.is_some())
            .collect();
        Ok(VolumesView { supported: true, why: None, sandboxes })
    }

    /// Remove `names`, volumes of the removed sandbox `sandbox`, for good:
    /// `sbx volume rm -f`. Refused while the sandbox exists, and for a name
    /// sbx does not list for it now. The caller confirmed with the person.
    /// sbxw's volumes kit for the name goes once no volume is left.
    pub async fn remove_volumes(&self, sandbox: &str, names: &[String]) -> Result<Removed, VolumesError> {
        let refused = |m: String| Err(VolumesError::Refused(m));
        if let Some(why) = self.volumes_unsupported() {
            return refused(why);
        }
        let sb = SandboxRef::parse(sandbox.trim()).map_err(|e| VolumesError::Refused(e.0.to_string()))?;
        if !sb.is_local() {
            return refused(LOCAL_ONLY.into());
        }
        if names.is_empty() {
            return refused(NO_NAME.into());
        }
        if names.len() > volumes::RM_LIMIT {
            return refused(format!("At most {} volumes are removed at a time", volumes::RM_LIMIT));
        }
        let mut asked: Vec<String> = Vec::new();
        for n in names {
            volumes::check_name(n).map_err(VolumesError::Refused)?;
            if !asked.contains(n) {
                asked.push(n.clone());
            }
        }
        let exists = |list: &[sbxw_sbx::SandboxInfo]| list.iter().any(|s| s.name == sb.name.as_str());
        if exists(&crate::svc::sandboxes::list_strict(&self.sbx).await?) {
            return refused(volumes::sandbox_exists(sb.name.as_str()));
        }
        let listed = self.sbx.volume_ls(&sb.name).await?;
        if let Some(stray) = asked.iter().find(|n| !volumes::listed_exactly(&listed, n)) {
            return refused(format!("'{stray}' is not a volume of {}", sb.name));
        }
        tracing::info!("removing volumes of '{}' for good: {}", sb.name, asked.join(", "));
        self.sbx.volume_rm(&asked).await?;
        // What sbx lists now says what went; a listing that fails leaves
        // the kit where it is.
        let Ok(left) = self.sbx.volume_ls(&sb.name).await else {
            return Ok(Removed { removed: asked, kit_removed: false });
        };
        let removed: Vec<String> = asked.into_iter().filter(|n| !volumes::listed_exactly(&left, n)).collect();
        let none_left = left.lines().all(|l| l.trim().is_empty());
        let gone = crate::svc::sandboxes::list_strict(&self.sbx).await.is_ok_and(|l| !exists(&l));
        let kit_removed = none_left && gone && self.store.remove_volumes_kit(&sb);
        Ok(Removed { removed, kit_removed })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::sbx_answer;
    use sbxw_sbx::runner::{Fake, Output};
    use std::sync::{Arc, Mutex};

    /// An app on an sbx of `version` that lists `sandboxes` and, per sandbox
    /// name, the volumes of `vols`; `volume rm` takes the named ones out.
    fn app_on(version: Option<&str>, sandboxes: &'static [&'static str], vols: &[(&str, &[&str])]) -> (tempfile::TempDir, Arc<App>, Arc<Fake>) {
        let vols: Mutex<Vec<(String, Vec<String>)>> = Mutex::new(vols.iter().map(|(s, v)| (s.to_string(), v.iter().map(|n| n.to_string()).collect())).collect());
        let fake = Fake::new(move |a: &[String]| {
            let words: Vec<&str> = a.iter().map(String::as_str).collect();
            match words.as_slice() {
                ["ls", ..] => crate::testing::ls(&sandboxes.iter().map(|n| (*n, "stopped")).collect::<Vec<_>>()),
                ["volume", "ls", "-q", "--sandbox", "broken"] => Output::fail(1, "ERROR: volume store unavailable"),
                ["volume", "ls", "-q", "--sandbox", name] => {
                    let v = vols.lock().unwrap();
                    Output::ok(&v.iter().filter(|(s, _)| s == name).flat_map(|(_, v)| v.iter()).map(|n| format!("{n}\n")).collect::<String>())
                }
                ["volume", "rm", "-f", names @ ..] => {
                    for (_, v) in vols.lock().unwrap().iter_mut() {
                        v.retain(|n| !names.contains(&n.as_str()));
                    }
                    Output::ok("")
                }
                _ => sbx_answer(a),
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let app = crate::app::AppBuilder {
            paths: crate::store::Paths::under(dir.path()),
            cfg: sbxw_core::config::Config::default(),
            sbx: sbxw_sbx::Sbx::new(fake.clone()),
            hosts: crate::hostsys::for_tests(&dir.path().join("hosts")),
            use_api_key: true,
            sbx_version: version.map(String::from),
        }
        .build();
        (dir, app, fake)
    }

    fn r(name: &str) -> SandboxRef {
        SandboxRef::parse(name).unwrap()
    }

    fn v(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    fn refusal(e: Result<Removed, VolumesError>) -> String {
        match e {
            Err(VolumesError::Refused(m)) => m,
            other => panic!("not a refusal: {other:?}"),
        }
    }

    #[tokio::test]
    async fn volumes_are_listed_by_sandbox_name_whether_the_sandbox_is_there_or_gone() {
        let (_d, app, fake) = app_on(Some("0.56.0"), &["live", "plain", "broken"], &[("gone", &["sandbox-volume-01", "sandbox-volume-02"]), ("live", &["sandbox-volume-03"])]);
        // "gone" was removed and keeps two volumes; "live" exists with one;
        // "empty" was removed and has none; "broken" exists and sbx cannot
        // list it; "plain" exists and never asked for a volume.
        app.store.write_volumes_kit(r("gone"), &v(&["/data", "/home/agent/.npm"])).unwrap();
        app.store.write_volumes_kit(r("empty"), &v(&["/data"])).unwrap();
        app.store.write_volumes_kit(r("broken"), &v(&["/data"])).unwrap();
        // No kit folder, but its recorded config asks for volumes.
        app.store
            .update(r("live"), |rec| rec.config_snapshot = Some(Box::new(sbxw_core::config::Config { volumes: v(&["/cache"]), ..Default::default() })))
            .unwrap();
        let view = app.volumes().await.unwrap();
        assert!(view.supported && view.why.is_none());
        let body = serde_json::to_value(&view).unwrap();
        assert_eq!(
            body["sandboxes"],
            serde_json::json!([
                { "sandbox": "broken", "exists": true, "declared": ["/data"], "volumes": [], "error": "exited with exit status 1:\nERROR: volume store unavailable" },
                { "sandbox": "gone", "exists": false, "declared": ["/data", "/home/agent/.npm"], "volumes": ["sandbox-volume-01", "sandbox-volume-02"] },
                { "sandbox": "live", "exists": true, "declared": [], "volumes": ["sandbox-volume-03"] },
            ]),
            "a name with no volume and no sandbox is left out, and so is a sandbox that asked for none"
        );
        let log = fake.log();
        assert_eq!(log.iter().filter(|c| c.starts_with("ls ")).count(), 1, "one sbx ls: {log:?}");
        assert!(!log.iter().any(|c| c.contains("--sandbox plain")), "{log:?}");
        assert!(!log.iter().any(|c| c.starts_with("volume rm")), "a listing removes nothing");

        // No volume anywhere: an empty list, not an error.
        let (_d, app, _) = app_on(Some("0.57.0"), &[], &[]);
        let view = app.volumes().await.unwrap();
        assert!(view.supported && view.sandboxes.is_empty());

        // An sbx older than 0.56, or one whose version is unknown: said, and sbx is not asked.
        for (version, why) in [(Some("0.55.2"), "Volumes need sbx 0.56 or newer: this sbx is 0.55.2."), (None, "Volumes need sbx 0.56 or newer: sbxw could not read this sbx's version.")] {
            let (_d, app, fake) = app_on(version, &["live"], &[("live", &["sandbox-volume-03"])]);
            app.store.write_volumes_kit(r("live"), &v(&["/data"])).unwrap();
            let view = app.volumes().await.unwrap();
            assert_eq!((view.supported, view.why.as_deref(), view.sandboxes.len()), (false, Some(why), 0));
            assert_eq!(refusal(app.remove_volumes("live", &v(&["sandbox-volume-03"])).await), why);
            assert!(fake.log().is_empty(), "{:?}", fake.log());
        }
    }

    #[tokio::test]
    async fn a_volume_is_removed_only_for_a_gone_sandbox_by_a_name_sbx_lists_and_the_kit_goes_last() {
        let (_d, app, fake) = app_on(Some("0.56.0"), &["live"], &[("gone", &["sandbox-volume-01", "sandbox-volume-02"]), ("live", &["sandbox-volume-03"]), ("other", &["sandbox-volume-04"])]);
        app.store.write_volumes_kit(r("gone"), &v(&["/data", "/home/agent/.npm"])).unwrap();
        app.store.write_volumes_kit(r("live"), &v(&["/data"])).unwrap();
        let kit = |n: &str| app.store.paths.volumes_kit(r(n)).join("spec.yaml").exists();
        let removals = || fake.log().iter().filter(|c| c.starts_with("volume rm")).cloned().collect::<Vec<_>>();

        // Refused, and sbx is asked to remove nothing.
        assert_eq!(refusal(app.remove_volumes("live", &v(&["sandbox-volume-03"])).await), "Remove live first: sbx removes a volume only once its sandbox is gone");
        assert_eq!(refusal(app.remove_volumes("gone", &v(&["sandbox-volume-04"])).await), "'sandbox-volume-04' is not a volume of gone", "another name's volume");
        assert_eq!(refusal(app.remove_volumes("gone", &v(&["sandbox-volume-01", "nope"])).await), "'nope' is not a volume of gone");
        for bad in ["-f", "--sandbox", "a b", ""] {
            assert_eq!(refusal(app.remove_volumes("gone", &v(&["sandbox-volume-01", bad])).await), format!("'{bad}' is not a volume name"));
        }
        assert_eq!(refusal(app.remove_volumes("gone", &[]).await), NO_NAME);
        assert_eq!(refusal(app.remove_volumes("box~gone", &v(&["sandbox-volume-01"])).await), LOCAL_ONLY);
        assert!(removals().is_empty(), "{:?}", fake.log());
        assert!(kit("gone") && kit("live"));

        // One of two: exactly that name, and the kit stays for the one left.
        let out = app.remove_volumes("gone", &v(&["sandbox-volume-02", "sandbox-volume-02"])).await.unwrap();
        assert_eq!(out, Removed { removed: v(&["sandbox-volume-02"]), kit_removed: false });
        assert_eq!(removals(), ["volume rm -f sandbox-volume-02"]);
        assert!(kit("gone"), "a volume is left: sbx reattaches it through this kit");

        // The last one: the kit folder goes with it, and nobody else's.
        let out = app.remove_volumes("gone", &v(&["sandbox-volume-01"])).await.unwrap();
        assert_eq!(out, Removed { removed: v(&["sandbox-volume-01"]), kit_removed: true });
        assert_eq!(removals(), ["volume rm -f sandbox-volume-02", "volume rm -f sandbox-volume-01"]);
        assert!(!kit("gone") && kit("live"));
        assert!(app.volumes().await.unwrap().sandboxes.iter().all(|s| s.sandbox != "gone"));
    }
}
