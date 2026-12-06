use super::*;
use crate::frontend::{check_frozen, FrozenCheckError, FrozenStage, FrozenTarget};
use crate::project::RegisteredModules;
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const MANIFEST: &str = "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n";
const MODULE: &str = "pub fn keep(x :: Bool) -> Bool do x end\n";
const MAIN: &str = "fn main() do nil end\n";
const LAW: &str = "from Flags import keep\nlaw keep(x :: Bool) -> Bool do x end\n";
const EDITED: &str = "# edit 😀\r\npub fn keep(x :: Bool) -> Bool do true end\r\n";
const TEST: &str = "test(\"one\") do\n  assert(true)\nend\n";
const LOCK: &str = "# saved 🔒\r\nversion = 1\r\npackages = []\r\n";

fn write(root: &Path, relative: &str, text: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn bounded(cancelled: &AtomicBool, allowance: usize) -> WorkControl<'_> {
    WorkControl::editor(
        cancelled,
        Instant::now() + Duration::from_secs(30),
        allowance,
    )
}

type Registration = Vec<(String, PathBuf, Option<PathBuf>, bool, String)>;

fn registration(project: &FrozenProject, work: &WorkControl<'_>) -> Registration {
    let mut registered = RegisteredModules::default();
    let root = project.root();
    let read = |path: &Path| {
        let text = project.input(path).unwrap().text();
        work.charge(text.len())?;
        Ok(text.to_owned())
    };
    registered
        .register_package(
            root,
            None,
            &project.modules()[root],
            project.entry(),
            work,
            &read,
        )
        .unwrap();
    for (package, paths) in project.modules() {
        work.charge(1).unwrap();
        if package != root {
            registered
                .register_package(root, Some(package), paths, None, work, &read)
                .unwrap();
        }
    }
    registered
        .graph
        .modules
        .into_iter()
        .zip(registered.module_sources)
        .map(|(module, text)| {
            (
                module.name,
                module.path,
                module.dependency_root,
                module.is_entry,
                text,
            )
        })
        .collect()
}

#[test]
fn complete_bundle_preserves_graph_membership_saved_bytes_and_original_registration_after_disk_edits(
) {
    let temp = tempfile::tempdir().unwrap();
    let workspace = temp.path().canonicalize().unwrap();
    let root = workspace.join("app");
    let dep = workspace.join("dep");
    let nested = root.join("libs/nested");
    let leaf = workspace.join("leaf");
    let manifest = format!(
        "# saved 😀\r\n[package]\r\nname = \"root\"\r\nversion = \"1.2.3\"\r\nentrypoint = \"run.mpl\"\r\n[dependencies]\r\na_relative = {{ path = \"../dep\" }}\r\nb_absolute = {{ path = {} }}\r\nc_alias = {{ path = \"../dep\" }}\r\nnested = {{ path = \"libs/nested\" }}\r\n[verify]\r\nlaw_roots = [\"policy/nested\", \"policy\"]\r\n",
        toml::Value::String(dep.to_str().unwrap().to_owned()),
    );
    let dependency_manifest = "[package]\nname = \"sibling\"\nversion = \"2.3.4\"\n[dependencies]\nleaf = { path = \"../leaf\" }\n";
    write(&root, "mesh.toml", &manifest);
    write(&root, "mesh.lock", LOCK);
    write(&root, "run.mpl", MAIN);
    write(&root, "flags.mpl", MODULE);
    write(&root, "policy/saved.law", LAW);
    write(&root, "policy/nested/open.law", LAW);
    write(&root, "tests/support.mpl", MODULE);
    write(&root, "tests/one.test.mpl", TEST);
    write(&dep, "mesh.toml", dependency_manifest);
    write(&dep, "helper.mpl", MODULE);
    write(&dep, "main.mpl", MAIN);
    write(
        &nested,
        "mesh.toml",
        "[package]\nname = \"nested\"\nversion = \"3.4.5\"\n",
    );
    write(&nested, "util.mpl", MODULE);
    write(
        &leaf,
        "mesh.toml",
        "[package]\nname = \"leaf\"\nversion = \"4.5.6\"\n",
    );
    write(&leaf, "leaf.mpl", MODULE);
    let edited_law = format!("# open 😃\r\n{LAW}");
    let overlays = BTreeMap::from([
        (
            root.join("mesh.toml"),
            Arc::from(format!("# unsaved\n{manifest}")),
        ),
        (root.join("mesh.lock"), Arc::from("# unsaved lock\n")),
        (dep.join("helper.mpl"), Arc::from(EDITED)),
        (
            root.join("policy/nested/open.law"),
            Arc::from(edited_law.as_str()),
        ),
        (root.join("policy/nested/virtual.law"), Arc::from(LAW)),
        (root.join("unsaved.mpl"), Arc::from(MODULE)),
    ]);
    let cancelled = AtomicBool::new(false);
    let work = bounded(&cancelled, 512 * 1024);
    let original = FrozenProject::capture(&root, &overlays, &work).unwrap();
    let selected =
        FrozenProject::capture_test(&root, Path::new("tests/one.test.mpl"), &overlays, &work)
            .unwrap();

    let expected_modules = BTreeMap::from([
        (
            root.clone(),
            ["flags.mpl", "run.mpl"].map(PathBuf::from).to_vec(),
        ),
        (dep.clone(), vec![PathBuf::from("helper.mpl")]),
        (nested.clone(), vec![PathBuf::from("util.mpl")]),
        (leaf.clone(), vec![PathBuf::from("leaf.mpl")]),
    ]);
    let expected_registration: Registration = vec![
        (
            "Flags".into(),
            PathBuf::from("flags.mpl"),
            None,
            false,
            MODULE.into(),
        ),
        (
            "Run".into(),
            PathBuf::from("run.mpl"),
            None,
            true,
            MAIN.into(),
        ),
        (
            "Util".into(),
            nested.join("util.mpl"),
            Some(nested.clone()),
            false,
            MODULE.into(),
        ),
        (
            "Helper".into(),
            dep.join("helper.mpl"),
            Some(dep.clone()),
            false,
            EDITED.into(),
        ),
        (
            "Leaf".into(),
            leaf.join("leaf.mpl"),
            Some(leaf.clone()),
            false,
            MODULE.into(),
        ),
    ];
    // The original and selected views have independent membership, but the
    // same original entry and package graph.
    let before: Vec<_> = [&original, &selected]
        .into_iter()
        .map(|frozen| {
            assert_eq!(frozen.modules(), &expected_modules);
            assert_eq!(frozen.entry(), Some(Path::new("run.mpl")));
            assert_eq!(
                frozen.dependency_roots().collect::<Vec<_>>(),
                [nested.as_path(), dep.as_path(), leaf.as_path(),]
            );
            let edges = &frozen.dependencies().direct_edges;
            assert_eq!(
                edges[&dep]
                    .iter()
                    .map(|edge| edge.as_ref().map(|edge| edge.key.as_str()))
                    .collect::<Vec<_>>(),
                [Some("a_relative"), None, Some("c_alias")]
            );
            assert_eq!(edges[&dep][0].as_ref().unwrap().path, "../dep");
            assert_eq!(edges[&dep][0].as_ref().unwrap().parent.name, "root");
            assert_eq!(edges[&dep][0].as_ref().unwrap().parent.version, "1.2.3");
            assert_eq!(edges[&nested][0].as_ref().unwrap().key, "nested");
            assert!(!edges.contains_key(&leaf));
            assert_eq!(
                frozen.pending(),
                &BTreeSet::from([
                    root.join("mesh.lock"),
                    root.join("mesh.toml"),
                    root.join("unsaved.mpl"),
                ])
            );
            let read_set = frozen.read_set(&work).unwrap();
            assert_eq!(read_set.manifest_path(), root.join("mesh.toml"));
            assert_eq!(read_set.manifest_text().as_bytes(), manifest.as_bytes());
            let laws = frozen.law_inputs(&work).unwrap();
            assert_eq!(laws.portable_law_roots(), ["policy", "policy/nested"]);
            assert_eq!(
                laws.files()
                    .iter()
                    .map(|file| (file.portable_path(), file.origin(), file.text()))
                    .collect::<Vec<_>>(),
                [
                    (
                        "policy/nested/open.law",
                        FrozenLawOrigin::OpenOverlay,
                        edited_law.as_str()
                    ),
                    (
                        "policy/nested/virtual.law",
                        FrozenLawOrigin::VirtualOverlay,
                        LAW
                    ),
                    ("policy/saved.law", FrozenLawOrigin::SavedDisk, LAW),
                ]
            );
            assert_eq!(registration(frozen, &work), expected_registration);
            (read_set, laws)
        })
        .collect();
    assert!(original.test().is_none());
    assert!(original.input(&root.join("tests/one.test.mpl")).is_none());
    assert_eq!(
        selected.test().unwrap().path(),
        Path::new("tests/one.test.mpl")
    );
    assert_eq!(
        selected.test().unwrap().modules(),
        ["flags.mpl", "run.mpl", "tests/support.mpl"].map(PathBuf::from)
    );

    // Ordinary saved edits after capture, before either conversion.
    write(&root, "mesh.toml", &manifest.replace("1.2.3", "1.2.4"));
    write(&root, "mesh.lock", &LOCK.replace("saved", "updated"));
    write(&root, "run.mpl", "fn main() do println(\"new\") end\n");
    write(&nested, "util.mpl", EDITED);
    write(
        &dep,
        "mesh.toml",
        &dependency_manifest.replace("2.3.4", "2.3.5"),
    );
    write(&root, "policy/saved.law", &edited_law);
    write(
        &root,
        "tests/one.test.mpl",
        "test(\"two\") do\n  assert(true)\nend\n",
    );

    for (frozen, (read_set, laws)) in [&original, &selected].into_iter().zip(before) {
        let bundle = frozen.to_bundle(&work).unwrap();
        assert_eq!(bundle.membership().len(), frozen.inputs.len());
        assert_eq!(bundle.sources().len(), read_set.inputs().len());
        for (source, input) in bundle.sources().iter().zip(read_set.inputs()) {
            assert_eq!(source.canonical_path, input.canonical_path());
            assert_eq!(source.text.as_bytes(), input.text().as_bytes());
            assert_eq!(source.open, input.is_overlay());
        }
        let json = serde_json::to_string(&bundle).unwrap();
        let decoded: FrozenBundle = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, bundle);
        let restored = FrozenProject::from_bundle(decoded, &work).unwrap();
        assert_eq!(restored.to_bundle(&work).unwrap(), bundle);
        assert_eq!(restored.read_set(&work).unwrap(), read_set);
        assert_eq!(restored.law_inputs(&work).unwrap(), laws);
        assert_eq!(restored.inputs, frozen.inputs);
        assert_eq!(restored.modules(), &expected_modules);
        assert_eq!(
            restored.dependencies().packages,
            frozen.dependencies().packages
        );
        assert_eq!(
            restored.dependencies().direct_edges,
            frozen.dependencies().direct_edges
        );
        assert_eq!(restored.entry(), frozen.entry());
        assert_eq!(restored.pending(), frozen.pending());
        assert_eq!(restored.test(), frozen.test());
        assert_eq!(
            restored
                .input(&root.join("mesh.lock"))
                .unwrap()
                .text()
                .as_bytes(),
            LOCK.as_bytes()
        );
        assert_eq!(restored.manifest(&root).unwrap().package.version, "1.2.3");
        assert_eq!(restored.manifest(&dep).unwrap().package.version, "2.3.4");
        assert_eq!(restored.manifest(&nested).unwrap().package.version, "3.4.5");
        assert_eq!(restored.manifest(&leaf).unwrap().package.version, "4.5.6");
        if restored.test().is_some() {
            assert_eq!(
                restored
                    .input(&root.join("tests/one.test.mpl"))
                    .unwrap()
                    .text(),
                TEST
            );
        }
        assert_eq!(registration(&restored, &work), expected_registration);
        let original_work = bounded(&cancelled, 512 * 1024);
        let restored_work = bounded(&cancelled, 512 * 1024);
        for (view, work) in [(frozen, &original_work), (&restored, &restored_work)] {
            assert!(matches!(
                check_frozen(view, FrozenTarget::Original, work),
                Err(FrozenCheckError::Deferred(FrozenStage::ParseAndLink))
            ));
            let expected = if view.test().is_some() {
                FrozenStage::TestPreprocessing
            } else {
                FrozenStage::TestNotCaptured
            };
            assert_eq!(
                check_frozen(view, FrozenTarget::SelectedTest, work).err(),
                Some(FrozenCheckError::Deferred(expected))
            );
        }
        assert_eq!(
            original_work.remaining_allowance(),
            restored_work.remaining_allowance()
        );
    }
}

#[test]
fn bundle_keeps_empty_optional_membership_and_distinct_equal_text_sources() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    write(&root, "mesh.toml", MANIFEST);
    write(&root, "flags.mpl", MODULE);
    write(&root, "other.mpl", MODULE);
    let cancelled = AtomicBool::new(false);
    let work = bounded(&cancelled, 512 * 1024);
    let frozen = FrozenProject::capture(&root, &BTreeMap::new(), &work).unwrap();
    let bundle = frozen.to_bundle(&work).unwrap();
    assert_eq!(bundle.sources().len(), 3);
    assert_eq!(bundle.membership().len(), 3);
    let restored = FrozenProject::from_bundle(bundle, &work).unwrap();
    assert_eq!(
        restored.read_set(&work).unwrap(),
        frozen.read_set(&work).unwrap()
    );
    assert!(restored.input(&root.join("mesh.lock")).is_none());
    assert!(restored.entry().is_none());
    assert!(restored.test().is_none());
    assert!(restored.pending().is_empty());
    assert!(restored.law_inputs(&work).unwrap().is_empty());
    assert_eq!(restored.laws().roots, [PathBuf::from(".")]);
}

#[test]
fn bundle_projection_and_reconstruction_share_sticky_normal_work_stops() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    write(&root, "mesh.toml", MANIFEST);
    write(&root, "flags.mpl", MODULE);
    let cancelled = AtomicBool::new(false);
    let measured = bounded(&cancelled, 512 * 1024);
    let frozen = FrozenProject::capture(&root, &BTreeMap::new(), &measured).unwrap();
    let after_capture = measured.remaining_allowance().unwrap();
    let bundle = frozen.to_bundle(&measured).unwrap();
    let after_projection = measured.remaining_allowance().unwrap();
    FrozenProject::from_bundle(bundle.clone(), &measured).unwrap();
    let projection = after_capture - after_projection;
    let reconstruction = after_projection - measured.remaining_allowance().unwrap();
    assert!(projection > MODULE.len());
    assert!(reconstruction > MODULE.len());
    let exact = bounded(&cancelled, projection + reconstruction);
    let actual = frozen.to_bundle(&exact).unwrap();
    FrozenProject::from_bundle(actual, &exact).unwrap();
    assert_eq!(exact.remaining_allowance(), Some(0));

    let short = bounded(&cancelled, projection - 1);
    assert_eq!(
        frozen.to_bundle(&short),
        Err(FrozenBundleError::Stopped(WorkStopped::Allowance))
    );
    assert_eq!(short.checkpoint(), Err(WorkStopped::Allowance));
    assert!(matches!(
        FrozenProject::from_bundle(bundle.clone(), &short),
        Err(FrozenBundleError::Stopped(WorkStopped::Allowance))
    ));
    let short = bounded(&cancelled, projection + reconstruction - 1);
    let actual = frozen.to_bundle(&short).unwrap();
    assert!(matches!(
        FrozenProject::from_bundle(actual, &short),
        Err(FrozenBundleError::Stopped(WorkStopped::Allowance))
    ));
    assert_eq!(short.checkpoint(), Err(WorkStopped::Allowance));
    assert_eq!(
        frozen.to_bundle(&short),
        Err(FrozenBundleError::Stopped(WorkStopped::Allowance))
    );

    let expired = WorkControl::editor(&cancelled, Instant::now(), projection + reconstruction);
    assert_eq!(
        frozen.to_bundle(&expired),
        Err(FrozenBundleError::Stopped(WorkStopped::Deadline))
    );
    assert!(matches!(
        FrozenProject::from_bundle(bundle.clone(), &expired),
        Err(FrozenBundleError::Stopped(WorkStopped::Deadline))
    ));
    let expired = WorkControl::editor(&cancelled, Instant::now(), reconstruction);
    assert!(matches!(
        FrozenProject::from_bundle(bundle.clone(), &expired),
        Err(FrozenBundleError::Stopped(WorkStopped::Deadline))
    ));

    let work = bounded(&cancelled, projection + reconstruction);
    cancelled.store(true, Ordering::Release);
    assert_eq!(
        frozen.to_bundle(&work),
        Err(FrozenBundleError::Stopped(WorkStopped::Cancelled))
    );
    cancelled.store(false, Ordering::Release);
    assert!(matches!(
        FrozenProject::from_bundle(bundle.clone(), &work),
        Err(FrozenBundleError::Stopped(WorkStopped::Cancelled))
    ));
    let work = bounded(&cancelled, reconstruction);
    cancelled.store(true, Ordering::Release);
    assert!(matches!(
        FrozenProject::from_bundle(bundle, &work),
        Err(FrozenBundleError::Stopped(WorkStopped::Cancelled))
    ));
    cancelled.store(false, Ordering::Release);
    assert_eq!(work.checkpoint(), Err(WorkStopped::Cancelled));
}

#[test]
fn bundle_shares_one_canonical_source_for_equal_owner_logical_keys() {
    // A positive owner-level identity fixture, not a filesystem alias
    // discovery test. The existing walker continues to reject symlinks.
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    write(&root, "mesh.toml", MANIFEST);
    write(&root, "flags.mpl", MODULE);
    write(&root, "other.mpl", MODULE);
    let cancelled = AtomicBool::new(false);
    let work = bounded(&cancelled, 512 * 1024);
    let mut frozen = FrozenProject::capture(&root, &BTreeMap::new(), &work).unwrap();
    let first = root.join("flags.mpl");
    let other = root.join("other.mpl");
    // Both logical members now describe an equal canonical input per the
    // read-set relation, with distinct text handles and intact module order.
    let first_source = frozen.inputs[&first].clone();
    let other_source = frozen.inputs.get_mut(&other).unwrap();
    other_source.canonical_path = first_source.canonical_path.clone();
    assert_eq!(other_source.text(), first_source.text());
    let read_set = frozen.read_set(&work).unwrap();
    assert_eq!(read_set.inputs().len(), 2);
    let bundle = frozen.to_bundle(&work).unwrap();
    assert_eq!(bundle.sources().len(), 2);
    assert_eq!(bundle.membership().len(), 3);
    let id = |path: &Path| {
        bundle
            .membership()
            .iter()
            .find(|(logical, _)| logical == path)
            .unwrap()
            .1
    };
    assert_eq!(id(&first), id(&other));
    let restored = FrozenProject::from_bundle(bundle, &work).unwrap();
    assert_eq!(restored.read_set(&work).unwrap(), read_set);
    assert_eq!(restored.modules(), frozen.modules());
    assert_eq!(restored.input(&other).unwrap().canonical_path(), first);
    assert!(Arc::ptr_eq(
        &restored.input(&first).unwrap().text,
        &restored.input(&other).unwrap().text
    ));
    assert_eq!(registration(&restored, &work), registration(&frozen, &work));
}
