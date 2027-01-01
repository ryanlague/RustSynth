//! Exercise real staging areas and signed bundles without touching developer data.
use super::{
    bundle::{self, Kind, Pack, Signed},
    install,
    source::{Directory, Source},
    state::{Home, State},
};
use anyhow::Result;
use ed25519_dalek::SigningKey;
use std::{fs, path::PathBuf};
pub(super) struct Fixture {
    _temp: tempfile::TempDir,
    src: PathBuf,
    pub releases: PathBuf,
    pub home: Home,
    key: SigningKey,
}

impl Fixture {
    pub fn new() -> Result<Self> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let key = SigningKey::from_bytes(&[42; 32]);
        fs::create_dir(root.join(".figurine"))?;
        fs::write(
            root.join(".figurine/device.json"),
            r#"{"hardware":"development","character":"Robin"}"#,
        )?;
        fs::write(
            root.join("updater.json"),
            serde_json::to_vec(
                &serde_json::json!({"public_key":hex::encode(key.verifying_key().as_bytes())}),
            )?,
        )?;
        let home = Home::open(root)?;
        let src = root.join("inputs");
        fs::create_dir_all(src.join("bin"))?;
        for subdir in [
            "sounds",
            "songs",
            "drum_kits",
            "characters",
            "mixers",
            "bands",
        ] {
            fs::create_dir_all(src.join("data").join(subdir))?;
        }
        let releases = root.join("releases");
        Ok(Self {
            _temp: temp,
            home,
            src,
            releases,
            key,
        })
    }
    pub fn pack(&self, kind: Kind, v: &str, bytes: &str) -> Result<Signed> {
        if kind.content() {
            fs::write(self.src.join("data/songs/test.json"), bytes)?;
        } else {
            fs::write(self.src.join("bin/figurine"), bytes)?;
            fs::write(self.src.join("bin/figurine-check"), "check")?;
        }
        bundle::pack(
            Pack {
                source: self.src.clone(),
                output: self.releases.clone(),
                kind,
                requires: "^1".parse()?,
                version: v.parse()?,
                hardware: vec!["development".into()],
            },
            &self.key,
        )
    }
    pub fn check(&self, s: &mut State) -> Result<()> {
        install::stage_updates(
            &self.home,
            s,
            &mut [Box::new(Directory(self.releases.clone()))],
            "today",
        )
    }
    fn working_release(&self, version: &str) -> Result<Signed> {
        // Include the version so distinct releases occupy distinct slots.
        let script = format!(
            r#"#!/bin/sh
if test -n "$BANDMATES_VALIDATE"; then exit 0; fi
if test -n "$BANDMATES_READY"; then echo {version} > "$BANDMATES_READY"; fi
exec sleep 5
"#
        );
        self.pack(Kind::Software, version, &script)
    }

    #[cfg(unix)]
    fn boot(&self, id: &str) -> Result<State> {
        let mut child = super::runtime::start(&self.home, id, &[], &false.into())?;
        child.kill()?;
        child.wait()?;
        self.home.state()
    }

    pub fn provision(&self) -> Result<State> {
        let mut s = State::default();
        self.working_release("1.0.0")?;
        self.pack(Kind::Content, "1.0.0", "{}")?;
        self.check(&mut s)?;
        let pair = install::next_pair(&s, "", self.home.options()?).unwrap();
        install::confirm(&mut s, pair);
        self.home.save(&s)?;
        Ok(s)
    }
}

#[test]
fn storage_math_does_not_wrap() {
    assert!(install::fits(6, 1, 2, 3));
    assert!(!install::fits(5, 1, 2, 3));
    assert!(!install::fits(u64::MAX, 1, 2, u64::MAX));
}
#[test]
fn same_boot_restart_and_opt_out_cannot_activate_software() -> Result<()> {
    let f = Fixture::new()?;
    let mut s = f.provision()?;
    f.pack(Kind::Security, "1.0.1", "new patch")?;
    f.pack(Kind::Software, "1.1.0", "new software")?;
    f.check(&mut s)?;
    let mut options = device::Updates::default();
    assert!(install::next_pair(&s, "today", options).is_none());
    assert_eq!(
        install::next_pair(&s, "tomorrow", options)
            .unwrap()
            .software
            .manifest()
            .kind,
        Kind::Software
    );
    options.software = false;
    assert_eq!(
        install::next_pair(&s, "tomorrow", options)
            .unwrap()
            .software
            .manifest()
            .kind,
        Kind::Security
    );
    options.security = false;
    assert!(install::next_pair(&s, "tomorrow", options).is_none());
    Ok(())
}
#[test]
fn target_protocol_signature_and_installed_bytes_are_checked() -> Result<()> {
    let f = Fixture::new()?;
    let s = f.provision()?;
    let mut item = s.active()?.software.signed.clone();
    let slot = f.home.slot(&item.manifest);
    bundle::verify_slot(&item.manifest, &slot)?;
    fs::write(slot.join("bin/figurine"), "altered")?;
    assert!(bundle::verify_slot(&item.manifest, &slot).is_err());
    item.manifest.protocols.clear();
    assert!(!item.manifest.compatible(&f.home.hardware));
    assert!(item.verify(&f.home.key).is_err());
    item.manifest.protocols.push(protocol::PLAYBACK_VERSION);
    item.manifest.hardware = vec!["pi-4".into()];
    assert!(!item.manifest.compatible(&f.home.hardware));
    Ok(())
}
#[test]
fn corrupted_source_fails_over_and_old_slots_are_bounded() -> Result<()> {
    let f = Fixture::new()?;
    let mut s = f.provision()?;
    let item = f.pack(Kind::Content, "1.1.0", "changed")?;
    let path = f.releases.join(item.manifest.asset());
    let backup = tempfile::tempdir()?;
    for file in fs::read_dir(&f.releases)? {
        let file = file?;
        fs::copy(file.path(), backup.path().join(file.file_name()))?;
    }
    fs::write(path, "truncated")?;
    assert!(f.check(&mut s).is_err());
    assert!(s.pending.is_empty());
    let mut sources: Vec<Box<dyn Source>> = vec![
        Box::new(Directory(f.releases.clone())),
        Box::new(Directory(backup.path().into())),
    ];
    install::stage_updates(&f.home, &mut s, &mut sources, "today")?;
    assert_eq!(
        s.pending[&Kind::Content]
            .signed
            .manifest
            .version
            .to_string(),
        "1.1.0"
    );
    for i in 2..6 {
        f.pack(Kind::Content, &format!("1.{i}.0"), &i.to_string())?;
        f.check(&mut s)?;
        assert_eq!(fs::read_dir(f.home.root.join("cache"))?.count(), 2);
        assert_eq!(fs::read_dir(f.home.root.join("slots"))?.count(), 3);
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn failed_start_and_interrupted_trial_restore_the_working_release() -> Result<()> {
    for interrupted in [false, true] {
        let f = Fixture::new()?;
        let mut s = f.provision()?;
        f.pack(
            Kind::Software,
            "1.2.0",
            "#!/bin/sh\nif test -n \"$BANDMATES_VALIDATE\"; then exit 0; fi\nexit 1\n",
        )?;
        f.check(&mut s)?;
        if interrupted {
            s.trial = install::next_pair(&s, "next", Default::default());
            f.home.save(&s)?;
        }
        let restored = f.boot("next")?;
        assert_eq!(
            restored.active()?.software.manifest().version.to_string(),
            "1.0.0"
        );
        assert!(restored.pending.is_empty() && restored.trial.is_none());
        assert_eq!(restored.rejected.len(), 1);
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn interrupted_trial_does_not_reject_a_newer_staged_release() -> Result<()> {
    let f = Fixture::new()?;
    let mut s = f.provision()?;
    let failed = f.working_release("1.1.0")?;
    f.check(&mut s)?;
    s.trial = install::next_pair(&s, "next", Default::default());
    f.home.save(&s)?;

    // A recovery check can fetch a newer release before the supervisor restarts.
    let replacement = f.working_release("1.2.0")?;
    f.check(&mut s)?;
    let restored = f.boot("next")?;
    assert_eq!(restored.rejected, [failed.manifest.sha256]);
    assert_eq!(
        restored.cache[&Kind::Software].manifest.sha256,
        replacement.manifest.sha256
    );
    assert_eq!(
        f.boot("later")?.active()?.software.manifest().sha256,
        replacement.manifest.sha256
    );
    Ok(())
}

#[test]
fn disabled_categories_and_dry_runs_preserve_state() -> Result<()> {
    let f = Fixture::new()?;
    let mut s = f.provision()?;
    let new = f.pack(Kind::Content, "1.2.0", "new")?;
    let old = s.active()?.content.manifest();
    assert!(old.changes(Some(old)).is_empty());
    assert_eq!(
        new.manifest.changes(Some(old)),
        ["update data/songs/test.json"]
    );
    let prefs = f.home.root.join(".figurine/preferences.json");
    fs::write(
        &prefs,
        r#"{"updates":{"content":false},"volume":{"limit":10}}"#,
    )?;
    f.check(&mut s)?;
    assert!(s.pending.is_empty());
    fs::write(&prefs, "{}")?;
    let state = f.home.root.join("state.json");
    let old = fs::read(&state)?;
    super::runtime::check(
        &f.home,
        super::source::directory(f.releases.clone()),
        super::runtime::Check::Preview,
    )?;
    assert_eq!(fs::read(&state)?, old);
    Ok(())
}

#[cfg(unix)]
#[test]
fn activation_times_change_only_on_successful_next_boot() -> Result<()> {
    let f = Fixture::new()?;
    let mut state = f.provision()?;
    let original = state.active()?.clone();
    f.working_release("1.1.0")?;
    f.check(&mut state)?;
    let before = f.home.state()?;
    assert_eq!(
        before.active()?.software.activated,
        original.software.activated
    );
    let after = f.boot("next")?;
    let current = after.active()?;
    assert_ne!(current.software.activated, original.software.activated);
    assert_eq!(current.content.activated, original.content.activated);
    assert_eq!(current.software.manifest().version.to_string(), "1.1.0");
    assert_eq!(
        after
            .previous
            .unwrap()
            .software
            .manifest()
            .version
            .to_string(),
        "1.0.0"
    );
    Ok(())
}

#[test]
fn newer_incompatible_content_does_not_hide_a_usable_release() -> Result<()> {
    let f = Fixture::new()?;
    let mut s = f.provision()?;
    f.pack(Kind::Content, "1.3.0", "compatible")?;
    f.pack(Kind::Content, "2.0.0", "requires new software")?;
    f.check(&mut s)?;
    assert_eq!(
        s.pending[&Kind::Content]
            .signed
            .manifest
            .version
            .to_string(),
        "1.3.0"
    );
    Ok(())
}

#[test]
fn stale_work_is_cleaned_without_touching_device_data() -> Result<()> {
    let f = Fixture::new()?;
    let state = f.provision()?;
    let tmp = f.home.root.join("work/.tmpinterrupted");
    fs::write(&tmp, "partial")?;
    let preferences = f.home.root.join(".figurine/preferences.json");
    fs::write(&preferences, "{}")?;
    install::clean(&f.home, &state)?;
    assert!(!tmp.exists());
    assert_eq!(fs::read_to_string(preferences)?, "{}");
    Ok(())
}

#[test]
fn completed_reload_survives_a_concurrent_download() -> Result<()> {
    let f = Fixture::new()?;
    let mut s = f.provision()?;
    let first = f.pack(Kind::Content, "1.1.0", "first")?;
    f.check(&mut s)?;
    let receipt = f.home.root.join(device::APPLIED);
    fs::write(&receipt, &first.manifest.sha256)?;
    f.pack(Kind::Content, "1.2.0", "second")?;
    f.check(&mut s)?;
    assert_eq!(
        f.home.state()?.pending[&Kind::Content]
            .signed
            .manifest
            .sha256,
        first.manifest.sha256
    );
    assert_eq!(fs::read_to_string(receipt)?, first.manifest.sha256);
    bundle::verify_slot(&first.manifest, &f.home.slot(&first.manifest))?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn corruption_after_activation_can_be_repaired_from_the_same_release() -> Result<()> {
    let f = Fixture::new()?;
    let mut state = f.provision()?;
    let update = f.working_release("1.1.0")?;
    f.check(&mut state)?;
    let active = f.boot("first")?;
    assert_eq!(
        active.active()?.software.manifest().version,
        update.manifest.version
    );
    let slot = f.home.slot(&update.manifest);
    fs::write(slot.join("bin/figurine"), b"broken")?;
    let mut fallback = f.boot("second")?;
    assert_eq!(
        fallback.active()?.software.manifest().version.to_string(),
        "1.0.0"
    );
    f.check(&mut fallback)?;
    bundle::verify_slot(&update.manifest, &slot)?;
    assert_eq!(
        f.boot("third")?.active()?.software.manifest().version,
        update.manifest.version
    );
    Ok(())
}

#[test]
fn recorded_audio_is_included_in_signed_content() -> Result<()> {
    let f = Fixture::new()?;
    fs::create_dir_all(f.src.join("data/audio"))?;
    fs::write(f.src.join("data/audio/voice.wav"), b"recording")?;
    let s = f.provision()?;
    let slot = f.home.slot(s.active()?.content.manifest());
    assert_eq!(fs::read(slot.join("data/audio/voice.wav"))?, b"recording");
    Ok(())
}
