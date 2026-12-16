//! `sbxw template`: snapshot a set-up sandbox so new ones start from it
//! (`template = "<tag>"` in sbxw.toml) instead of re-running every kit install.
//! A local snapshot needs no registry request (sbx 0.48).
//!
//! A snapshot holds the sandbox's files outside the workspace, including its
//! secrets (`sbxw_core::templates::SECRETS`): the agent token sbxw put there
//! and the agent's sign-in file. They are removed before the save (a sandbox
//! made from the template gets its own token on its first `sbxw up`) and put
//! back afterwards. Only a Claude Code sandbox is saved: where another agent
//! keeps its sign-in is not verified, so it could not be kept out.

use super::runtime;
use anyhow::{bail, Context, Result};
use sbxw_core::names::SandboxName;
use sbxw_core::templates::SECRETS;
use sbxw_sbx::Sbx;

pub fn save(name: &str, tag: &str) -> Result<()> {
    let name = SandboxName::parse(name)?;
    if tag.starts_with('-') || tag.trim().is_empty() {
        bail!("'{tag}' is not a template tag");
    }
    let rt = runtime();
    let sbx = Sbx::process();
    let Some(row) = rt.block_on(sbx.lookup(&name)) else {
        bail!("no sandbox named '{name}' — `sbxw ls` lists them");
    };
    let rec = sbxw_daemon::store::Store::open(sbxw_daemon::store::Paths::from_home()).get(&name);
    if let Some(why) = sbxw_daemon::provision::template_refusal(sbxw_daemon::provision::existing_kind(&rec, &row.agent), &row.agent) {
        bail!("{why}");
    }

    // Read, then remove, while the guest runs; a stopped one is started for it.
    if !rt.block_on(sbx.is_running(&name)) {
        println!("starting '{name}' to take its secrets out before the snapshot…");
        rt.block_on(sbx.run_detached(&name)).context("could not start the sandbox")?;
        if !rt.block_on(sbx.wait_until_running(&name, std::time::Duration::from_secs(60))) {
            bail!("'{name}' did not come up — nothing was saved");
        }
    }
    let mut kept: Vec<(&str, Vec<u8>)> = Vec::new();
    for path in SECRETS {
        let out = rt.block_on(sbx.exec(&name, &["cat", path], None))?;
        if out.success() {
            kept.push((path, out.stdout));
        }
    }
    let scrub: Vec<&str> = ["rm", "-f"].into_iter().chain(SECRETS).collect();
    let out = rt.block_on(sbx.exec(&name, &scrub, None))?;
    if !out.success() {
        bail!("could not remove the sandbox's secrets before the snapshot — nothing was saved: {}", String::from_utf8_lossy(&out.stderr).trim());
    }

    println!("saving '{name}' as template {tag}…");
    let saved = sbxw_sbx::interactive(&sbxw_sbx::template_save_args(&name, tag));

    // Put the secrets back whatever the save did: the sandbox is still in use.
    let mut restored = true;
    if rt.block_on(sbx.wait_until_running(&name, std::time::Duration::from_secs(5))) {
        for (path, data) in &kept {
            restored &= rt.block_on(sbx.write_file(&name, path, data, true)).is_ok();
        }
    } else {
        restored = kept.is_empty();
    }
    if !restored {
        eprintln!("note: '{name}' is stopped — its agent token and credentials come back on `sbxw up {name}`");
    }
    saved?;
    println!("saved {tag}. Start new sandboxes from it with, in sbxw.toml:\n\n  template = \"{tag}\"\n");
    println!("It holds this sandbox's installed tools and files outside the workspace (secrets removed) — keep it on this host.");
    Ok(())
}

pub fn ls() -> Result<()> {
    sbxw_sbx::interactive(&["template".into(), "ls".into()])
}
