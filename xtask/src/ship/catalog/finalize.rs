use super::*;

struct Page<'a> {
    product: &'a Product,
    layout: Layout,
    release: Value,
    body: String,
    proof: checks::Table,
}

impl<'a> Page<'a> {
    fn prepare(pair: &Pair, p: &'a Product) -> Result<Self> {
        let r = assets::get_public(p)?;
        ensure!(
            assets::owned(p, pair, &r)? && r["immutable"] != true,
            "release cannot be finalized"
        );
        let assets = assets::index(&r)?;
        let named = assets.keys().cloned().collect();
        let layout = Layout::new(p, &pair.sdk, assets.keys().any(|n| n.ends_with(".msi")));
        layout.check_names(&named)?;
        let proof = checks::hashes(&p.dist, &named)?;
        ensure!(
            assets::missing(&r, &p.dist, &proof, true)?.is_empty(),
            "release changed since audit"
        );
        for arch in ARCHES {
            let prefix = if p.repo == CORE { "" } else { "desktop-" };
            let record = json(
                &p.dist
                    .join(format!("provenance-{prefix}windows-{arch}.json")),
            )?;
            super::super::windows::check_payload(p, arch, &record)?;
        }
        let catalog = Catalog::build(p, &layout, &p.dist)?;
        let body = notes(p, pair, Some(&catalog.sha256));
        Ok(Self {
            product: p,
            layout,
            release: r,
            body,
            proof,
        })
    }

    fn verify(&self, r: &Value, body: &str, removed: &BTreeSet<String>) -> Result<()> {
        let original = assets::index(&self.release)?;
        let current = assets::index(r)?;
        ensure!(
            id(r)? == id(&self.release)?
                && r["name"] == self.release["name"]
                && r["draft"] == false
                && r["body"] == body
                && r["immutable"] != true,
            "release edited during finalization"
        );
        ensure!(
            current.len() + removed.len() == self.proof.len(),
            "unexpected asset changes"
        );
        for (n, h) in &self.proof {
            if removed.contains(n) {
                ensure!(
                    self.layout.obsolete.contains(n) && !current.contains_key(n),
                    "unexpected removal"
                );
            } else {
                let a = current.get(n).context("release download disappeared")?;
                ensure!(
                    id(a)? == id(original[n])?
                        && a["digest"] == format!("sha256:{h}")
                        && a["size"] == original[n]["size"],
                    "release asset changed: {n}"
                );
            }
        }
        Ok(())
    }

    fn stage(&mut self, pair: &Pair) -> Result<()> {
        let p = self.product;
        let before = assets::get_public(p)?;
        self.verify(&before, field(&self.release, "body")?, &BTreeSet::new())?;
        let temp = tempfile::tempdir_in(pair.tmp.path())?;
        let file = temp.path().join(NAME);
        let catalog = Catalog::build(p, &self.layout, &p.dist)?;
        fs::write(&file, serde_json::to_vec_pretty(&catalog)?)?;
        let generated: Catalog = serde_json::from_slice(&fs::read(&file)?)?;
        generated.verify(p, &self.layout, &p.dist)?;
        if !self.proof.contains_key(NAME) {
            assets::supplement(p, temp.path(), &BTreeSet::from([NAME.to_owned()]))?;
            let after = assets::get_public(p)?;
            let mut old = after.clone();
            old["assets"]
                .as_array_mut()
                .context("missing assets")?
                .retain(|a| a["name"] != NAME);
            self.verify(&old, field(&self.release, "body")?, &BTreeSet::new())?;
            self.proof.insert(NAME.to_owned(), digest(&file)?);
            self.release = after;
        }
        let actual = p.dist.join(NAME);
        ensure!(
            fs::read(&file)? == fs::read(&actual)?,
            "public checksum index differs"
        );
        self.verify(
            &self.release,
            field(&self.release, "body")?,
            &BTreeSet::new(),
        )?;
        pair.record(
            "download index",
            json!({"repository":p.repo,"downloads":catalog.sha256.len(),"sha256":digest(&actual)?}),
        )
    }

    fn tidy(&self, pair: &Pair) -> Result<()> {
        let p = self.product;
        actions::require_tag(p, &p.tag())?;
        let path = format!("repos/{}/releases/{}", p.repo, id(&self.release)?);
        let mut removed = BTreeSet::new();
        self.verify(
            &assets::get_public(p)?,
            field(&self.release, "body")?,
            &removed,
        )?;
        if self.release["body"] != self.body {
            write_api("PATCH", &path, &json!({"body":self.body}))?;
        }
        let original = assets::index(&self.release)?;
        for name in self
            .layout
            .obsolete
            .iter()
            .filter(|n| original.contains_key(*n))
        {
            let current = assets::get_public(p)?;
            self.verify(&current, &self.body, &removed)?;
            let asset = id(original[name])?;
            // IDs bind the removal to the exact previously downloaded record.
            // No wildcards, clobbers or repeat writes after a timeout.
            write_api(
                "DELETE",
                &format!("repos/{}/releases/assets/{asset}", p.repo),
                &Value::Null,
            )?;
            removed.insert(name.clone());
        }
        self.verify(&assets::get_public(p)?, &self.body, &removed)?;
        pair.record("final downloads",json!({"repository":p.repo,"count":self.layout.downloads.len()+1,"removed":removed.len()}))
    }
}

pub(in crate::ship) fn finish(pair: &Pair) -> Result<()> {
    let mut core = Page::prepare(pair, &pair.core)?;
    let mut desktop = Page::prepare(pair, &pair.desktop)?;
    core.stage(pair)?;
    desktop.stage(pair)?;
    // Neither release loses a single build record until both indexes have
    // round-tripped through the public download URL.
    core.tidy(pair)?;
    desktop.tidy(pair)?;
    Ok(())
}
