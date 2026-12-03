//! Source-bound diagnostics on the exact audited Bind #57 package. No proof
//! artifact or replacement transition is constructed by these tests.
use super::*;
use mesh_codegen::mir::{lower::LoweredSignature, MirExpr};
use mesh_verify_core::scalar::{Sort, Value};
use verify_proof::model::guarded_probe::{self, evaluator as probe};

const ASSESS: &str = "10bcdc9534f6b571f580eead5e8eff21750a8b8edcb7b84e8f1ba6a8ee662abd";
const FILES: &[(&str, &str)] = &[
    (
        "ingest_quota.mpl",
        "ba0c8e13281b1f34f229379ea19abf8e0023eca17918105ad341dde3f9395bdc",
    ),
    (
        "laws-pending/division.law",
        "d81d2697c6b72df2ceea990713b3eeb4b61c568f454970103580d849b950867f",
    ),
    (
        "laws/domain.law",
        "81bbaecb0f2293d21a09552e17060c1a8e1af89ea4b0d543648f8da9aef65068",
    ),
    (
        "laws/policy.law",
        "cb6e27196321f043cee4743b508e5f633644d853e69e95558d3a76c98e965efd",
    ),
    (
        "laws/transition.law",
        "a7460a1f07c3460f5a916a16836d78a6c238f9b0cc1424f9ecffcd3b70d08457",
    ),
    (
        "mesh.toml",
        "cf14e4b2bceaae7ab00dfaeceb487130b26c310481a7b8e90de1959a7700f134",
    ),
    (
        "tests/ingest_quota.test.mpl",
        "ec61f3e1f9ddd947a41a396a4b14368ce636b2ef9c65a2d9d254107e2f3eba4c",
    ),
];

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bind-assess-observation")
}

fn historical(name: &str) -> serde_json::Value {
    let hash = match name {
        "active-inventory" => "aec42040fbb32fc07643e68c9911fbc8627e695ce34a5201eafd4f3993eed6b8",
        "pending-inventory" => "64862d9b4418a8f9f3931ac4512f4bdc84ccc5f93e6bb0910e4ba9ebd7224f26",
        "active-native" => "24504f98effe936e413a1170b830c88f414d7a897884a1ddabd6a4bbf19cbf05",
        "active-reference" => "02844464738bf5cee00b6744aab2d9ba126671b4163cfdbd06ebc2c7e793eb77",
        "active-independent" => "238bfb6315fd4bba863438658dd77e4715c8e7cbd29d1436169af07b6e032072",
        _ => panic!("unknown archived command"),
    };
    let raw = fs::read(fixture_root().join(format!("historical/{name}.json"))).unwrap();
    assert_eq!(format!("{:x}", Sha256::digest(&raw)), hash);
    serde_json::from_slice(&raw).unwrap()
}

struct Fixture {
    _directory: tempfile::TempDir,
    project: ProjectData,
    checked: CheckedProject,
    modules: Vec<MirModule>,
    signatures: Vec<Vec<LoweredSignature>>,
    laws: BTreeMap<String, BoundLaw>,
}

impl Fixture {
    fn new(edit: Option<(&str, &str)>) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        for (path, hash) in FILES {
            let bytes = fs::read(fixture_root().join("project").join(path)).unwrap();
            assert_eq!(format!("{:x}", Sha256::digest(&bytes)), *hash, "{path}");
            let bytes = if let ("ingest_quota.mpl", Some((before, after))) = (*path, edit) {
                let text = String::from_utf8(bytes).unwrap();
                assert_eq!(text.matches(before).count(), 1);
                text.replacen(before, after, 1).into_bytes()
            } else {
                bytes
            };
            let destination = root.join(path);
            fs::create_dir_all(destination.parent().unwrap()).unwrap();
            fs::write(destination, bytes).unwrap();
        }
        let mut reporter = Reporter::stderr(mesh_diagnostics::Format::Json);
        let mesh_pkg::frontend::Analysis {
            manifest,
            project,
            mut checked,
            files,
            ..
        } = mesh_pkg::frontend::check(
            mesh_pkg::frontend::Target::Project { root },
            &mesh_pkg::frontend::CheckOptions::cli(),
        )
        .report(&mut reporter)
        .unwrap();
        let package = &manifest.as_ref().unwrap().package.name;
        assert_eq!(package, "bind-ingestquota");
        let active = laws::discover(root, manifest.as_ref()).unwrap();
        assert_eq!(active.roots, [PathBuf::from("laws")]);
        let mut bound = BTreeMap::new();
        // The pending file is bound only for observation; never change the
        // manifest or add it to the actual verification roots.
        for (paths, archive) in [
            (active.paths, "active-inventory"),
            (
                vec![PathBuf::from("laws-pending/division.law")],
                "pending-inventory",
            ),
        ] {
            let expected = historical(archive);
            let expected = expected["laws"].as_array().unwrap();
            let mut count = 0;
            for law_source in parse_law_files(root, &paths, &mut reporter).unwrap() {
                let Parsed::Laws(parsed) = law_source.parsed else {
                    panic!("unexpected logic file");
                };
                for law in bind_file(
                    package,
                    &law_source.path,
                    &law_source.file,
                    parsed,
                    &project,
                    &checked,
                )
                .unwrap()
                {
                    let name = &law.entry.target.function;
                    let entry = expected
                        .iter()
                        .find(|row| row["target"]["function"] == name.as_str())
                        .unwrap();
                    let actual = serde_json::to_value(LawReport {
                        entry: &law.entry,
                        proof_location: law.proof.as_ref().map(|proof| &proof.location),
                        verdict: None,
                        unsupported_at: None,
                        backend: None,
                        assurance: None,
                        failure_code: None,
                    })
                    .unwrap();
                    if edit.is_none() {
                        assert_eq!(&actual, entry, "{name}");
                    } else {
                        for key in ["target", "access", "location"] {
                            assert_eq!(actual[key], entry[key], "{name}: {key}");
                        }
                        if name != "assess" {
                            assert_eq!(
                                actual["requirement_digest"], entry["requirement_digest"],
                                "{name}"
                            );
                        }
                    }
                    count += 1;
                    assert!(bound.insert(name.clone(), law).is_none());
                }
            }
            assert_eq!(count, expected.len());
        }
        assert_eq!(bound.len(), 13);
        let ids = source_ids(&project);
        let mut lowering = crate::VerificationLowering::default();
        let modules = crate::lower_checked_modules(
            &project,
            &mut checked,
            |parse| ids.get(&std::ptr::from_ref(parse)).copied(),
            &files,
            Some(&mut lowering),
            &mut reporter,
        )
        .unwrap();
        Self {
            _directory: directory,
            project,
            checked,
            modules,
            signatures: lowering.signatures,
            laws: bound,
        }
    }

    fn assess(&self) -> &BoundLaw {
        &self.laws["assess"]
    }

    fn dependency(&self, path: &[&str]) -> probe::Model {
        self.dependency_result(path).unwrap()
    }

    fn dependency_result(
        &self,
        path: &[&str],
    ) -> Result<probe::Model, verify_solver::EncodingError> {
        let parent = self.assess();
        let law = &self.laws[*path.last().unwrap()];
        let expected_source = MirSourceId(self.project.module_parses.len());
        let (module, signatures) = mesh_codegen::mir::lower::lower_module_to_mir_with_signatures(
            &law.expected,
            &law.expected_types,
            "",
            &Default::default(),
            &Default::default(),
            &[],
            |_| Some(expected_source),
        )
        .unwrap();
        let symbol =
            mesh_codegen::verification_function_symbol("", &law.entry.target.function, false);
        let function = lowered_function(&module, &symbol).unwrap();
        let mut entries = signatures.iter().filter(|entry| entry.symbol == symbol);
        let entry = entries.next().unwrap();
        assert!(entries.next().is_none());
        let range = law
            .expected
            .tree()
            .fn_defs()
            .next()
            .unwrap()
            .syntax()
            .text_range();
        assert_eq!(entry.declaration, range);
        assert_eq!(entry.source_name, law.source_symbol);
        assert_eq!(entry.source_file, Some(expected_source));
        assert_eq!(law.expected_types.types.get(&range), Some(&law.signature));
        assert_eq!(entry.signature, law.signature);
        with_checked_contextual_law(
            parent,
            parent.context.as_ref().unwrap(),
            &self.project,
            &self.checked,
            &self.modules,
            &self.signatures,
            |session, checked, _| {
                let model = guarded_probe::extract_dependency(
                    session,
                    checked,
                    guarded_probe::DependencyLaw {
                        path,
                        symbol: &law.symbol,
                        expected: verify_proof::CheckedCallee {
                            function,
                            signature: &law.signature,
                            registry: &law.expected_types.type_registry,
                            lowering: Some(entry),
                        },
                        requirement: &law.entry.requirement_digest,
                        caller_requirement: &parent.entry.requirement_digest,
                        caller_source: &self.project.module_sources[parent.module_id.0 as usize],
                    },
                )?;
                assert!(session.canonical_digest(&[]).is_err());
                assert!(session.project_model_digest(&[]).is_err());
                assert!(session.admit_contextual_result(checked).is_err());
                Ok(model)
            },
        )
    }
}

fn archived_assess(name: &str) -> serde_json::Value {
    historical(name)["laws"]
        .as_array()
        .unwrap()
        .iter()
        .find(|law| law["target"]["function"] == "assess")
        .unwrap()
        .clone()
}

#[test]
fn authentic_assess_checked_requirement_and_ordinary_refusal() {
    let fixture = Fixture::new(None);
    let law = fixture.assess();
    assert_eq!(law.entry.requirement_digest, ASSESS);
    assert!(law.proof.is_none());
    assert_eq!(
        law.premise.as_ref().unwrap().source_symbol,
        "valid_assess_domain"
    );
    assert_eq!(
        law.context
            .as_ref()
            .unwrap()
            .nominal_owners
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        [
            "ProjectLimits",
            "ProjectState",
            "QuotaDecision",
            "QuotaTime"
        ]
    );
    for (backend, verdict, archived) in [
        (Backend::Native, false, "active-native"),
        (Backend::Native, true, "active-independent"),
        (Backend::Reference, false, "active-reference"),
        (Backend::Reference, true, "active-reference"),
    ] {
        let archived = archived_assess(archived);
        assert_eq!(archived["status"], "unverified");
        let directory = tempfile::tempdir().unwrap();
        let emit = directory.path().join("proofs");
        let error = prove(
            law,
            &fixture.project,
            &fixture.checked,
            &fixture.modules,
            &fixture.signatures,
            verify_proof::Settings {
                emit: Some(&emit),
                verdict,
            },
            Mode::Verify(backend),
        )
        .err()
        .expect("actual assess must refuse before solver");
        assert_eq!(error.code, Code::LawUnverified);
        assert_eq!(error.reason, archived["reason"].as_str().unwrap());
        let location = error.location.unwrap();
        assert_eq!(location.file, MirSourceId(law.module_id.0 as usize));
        assert_eq!(
            u64::from(location.span.start),
            archived["unsupported_at"]["start"].as_u64().unwrap()
        );
        assert_eq!(
            u64::from(location.span.end),
            archived["unsupported_at"]["end"].as_u64().unwrap()
        );
        assert!(!emit.exists());
    }
}

#[test]
fn authentic_assess_guarded_extraction_stops_at_checked_return() {
    let fixture = Fixture::new(None);
    let law = fixture.assess();
    let index = fixture
        .project
        .compilation_order
        .iter()
        .position(|id| *id == law.module_id)
        .unwrap();
    let actual = lowered_function(&fixture.modules[index], &law.symbol).unwrap();
    let mut returns: Vec<_> = actual
        .body
        .descendants()
        .into_iter()
        .filter_map(|expr| match expr {
            MirExpr::Return(_, _) => expr.source_span(),
            _ => None,
        })
        .collect();
    assert_eq!(returns.len(), 2);
    returns.sort_by_key(|location| location.span.start);
    let source = &fixture.project.module_sources[law.module_id.0 as usize];
    let first = returns[0];
    assert!(source[first.span.start as usize..first.span.end as usize]
        .starts_with("return (ProjectState"));
    with_checked_contextual_law(
        law,
        law.context.as_ref().unwrap(),
        &fixture.project,
        &fixture.checked,
        &fixture.modules,
        &fixture.signatures,
        |session, checked, _| {
            let error = guarded_probe::extract(session, checked, ASSESS)
                .err()
                .expect("not a complete contextual result model");
            // Earlier completed helpers are diagnostic metadata only, not an
            // executable partial assess or evidence after failed extraction.
            let names: BTreeSet<_> = session
                .definitions()
                .iter()
                .filter_map(|definition| {
                    definition
                        .checked_source
                        .as_ref()
                        .map(|source| source.name.as_str())
                })
                .collect();
            for name in [
                "valid_assess_domain",
                "round_up",
                "refill_credit",
                "utc_day",
                "rate_retry_seconds",
                "reserve_budget",
                "quota_admitted",
            ] {
                assert!(names.contains(name), "{name}: {}", error.reason);
            }
            assert!(
                error.reason.starts_with("implementation:"),
                "{}",
                error.reason
            );
            assert!(error.reason.contains("Never"), "{}", error.reason);
            let at = error
                .location
                .expect("checked source location of unsupported return");
            assert!(
                first.file == at.file
                    && first.span.start < at.span.end
                    && at.span.start < first.span.end,
                "expected first checked Return, got {at:?}: {}",
                error.reason
            );
            assert!(
                at.span.end <= returns[1].span.start,
                "frontier must not skip the first Return"
            );
            assert!(session.admit_contextual_result(checked).is_err());
            Ok(())
        },
    )
    .unwrap();
}

fn scalar_args(values: &[i64]) -> Vec<probe::Value> {
    values
        .iter()
        .map(|value| probe::Value::Scalar(Value::Int(*value)))
        .collect()
}
fn same(value: i64) -> probe::Observation {
    probe::Observation::Compared {
        actual: probe::Value::Scalar(Value::Int(value)),
        expected: probe::Value::Scalar(Value::Int(value)),
    }
}
fn compare(model: &probe::Model, args: &[i64], result: i64) {
    assert_eq!(
        model.observe(model.identity(), &scalar_args(args)),
        Ok(same(result))
    );
}

#[test]
fn authentic_assess_reachable_guarded_division_and_eager_mutation() {
    let source = Fixture::new(None);
    let absent = source
        .dependency_result(&["refill_credit", "rate_retry_seconds"])
        .err()
        .expect("a separately checked but non-called helper must refuse");
    assert!(
        absent
            .reason
            .contains("missing actual checked dependency call"),
        "{}",
        absent.reason
    );
    let round = source.dependency(&["refill_credit", "round_up"]);
    for (args, value) in [
        ([7, 0], 0),
        ([7, 3], 3),
        ([6, 3], 2),
        ([i64::MAX, 1], i64::MAX),
        ([i64::MIN, -1], 0),
    ] {
        compare(&round, &args, value);
    }
    let refill = source.dependency(&["refill_credit"]);
    for (args, value) in [
        ([100, 20, 2, 0], 0),
        ([100, 20, 2, 10], 40),
        ([100, 20, 8, 10], 100),
        ([100, 20, 9, 10], 100),
    ] {
        compare(&refill, &args, value);
    }
    let day = source.dependency(&["utc_day"]);
    // This is a helper-level signed observation, not an assess-domain claim.
    for (unix_ms, expected) in [(-1, 0), (-86_400_001, -1), (86_400_001, 1)] {
        compare(&day, &[unix_ms], expected);
    }
    let retry = source.dependency(&["rate_retry_seconds"]);
    for (args, value) in [
        ([-1, 1], 0),
        ([999_999_999, 1], 1),
        ([1_000_000_000, 1], 2),
        ([0, 1_000_000_001], 2),
    ] {
        compare(&retry, &args, value);
    }
    let changed = Fixture::new(Some((
        "if value <= 0 || unit <= 0 do",
        "if value <= 0 || unit <  0 do",
    )));
    assert_eq!(changed.assess().entry.requirement_digest, ASSESS);
    let edited = changed.dependency(&["refill_credit", "round_up"]);
    assert_eq!(edited.identity().requirement, round.identity().requirement);
    assert_ne!(edited.identity().model, round.identity().model);
    assert_eq!(
        edited.observe(round.identity(), &scalar_args(&[7, 0])),
        Err(probe::Error::StaleIdentity)
    );
    assert_eq!(
        edited.observe(edited.identity(), &scalar_args(&[7, 0])),
        Err(probe::Error::Undefined(probe::Root::Actual))
    );
    compare(&edited, &[7, 3], 3);
    let eager = Fixture::new(Some(("  if capacity < 0 || credit < 0 || credit > capacity || elapsed < 0 || rate <= 0 do", "  let probe_unused = (capacity - credit) / rate\n  if capacity < 0 || credit < 0 || credit > capacity || elapsed < 0 || rate <= 0 do")));
    assert_eq!(eager.assess().entry.requirement_digest, ASSESS);
    let edited = eager.dependency(&["refill_credit"]);
    assert_eq!(
        edited.observe(edited.identity(), &scalar_args(&[100, 20, 2, 0])),
        Err(probe::Error::Undefined(probe::Root::Actual))
    );
    compare(&edited, &[100, 20, 2, 10], 40);
}

fn record(name: &str, fields: &[&str], values: &[i64]) -> probe::Value {
    probe::Value::Record(
        probe::Record {
            package: "bind-ingestquota".into(),
            module: "IngestQuota".into(),
            name: name.into(),
            fields: fields
                .iter()
                .map(|field| ((*field).into(), Sort::Int))
                .collect(),
        },
        values.iter().map(|value| Value::Int(*value)).collect(),
    )
}

#[test]
fn authentic_assess_actual_premise_and_stale_checked_binding() {
    let fixture = Fixture::new(None);
    let predicate = &fixture.laws["valid_assess_domain"];
    let model = with_checked_contextual_law(
        predicate,
        predicate.context.as_ref().unwrap(),
        &fixture.project,
        &fixture.checked,
        &fixture.modules,
        &fixture.signatures,
        |session, checked, _| {
            guarded_probe::extract(session, checked, &predicate.entry.requirement_digest)
        },
    )
    .unwrap();
    for (rate, expected) in [(4, true), (0, false)] {
        let args = [
            record(
                "ProjectLimits",
                &["bytes_per_second", "burst_bytes", "daily_bytes"],
                &[rate, 2, 10],
            ),
            record(
                "ProjectState",
                &["credit", "monotonic_ns", "utc_day", "used_bytes"],
                &[1_000_000_000, 0, 0, 0],
            ),
            record("QuotaTime", &["unix_ms", "monotonic_ns"], &[0, 0]),
            probe::Value::Scalar(Value::Int(1)),
        ];
        let value = probe::Value::Scalar(Value::Bool(expected));
        assert_eq!(
            model.observe(model.identity(), &args),
            Ok(probe::Observation::Compared {
                actual: value.clone(),
                expected: value
            })
        );
    }
    let changed = Fixture::new(Some((
        "let valid_limits = limits.bytes_per_second > 0",
        "let valid_limits = limits.bytes_per_second >=0",
    )));
    assert_ne!(changed.assess().entry.requirement_digest, ASSESS);
    let prior = fixture.assess();
    let result: Result<(), verify_solver::EncodingError> = with_checked_contextual_law(
        prior,
        prior.context.as_ref().unwrap(),
        &changed.project,
        &changed.checked,
        &changed.modules,
        &changed.signatures,
        |_, _, _| panic!("stale checked premise must not enter model extraction"),
    );
    let error = result
        .err()
        .expect("stale checked premise binding must refuse");
    assert!(
        error
            .reason
            .contains("checked premise declaration disagrees"),
        "{}",
        error.reason
    );
}

// The caller has already checked the exact concrete nominal declaration and
// owner. Mirror only the zero-argument nominal representation equivalence
// in typeck's unifier; never use general unification for this assertion.
fn checked_return_payload_matches(actual: Option<&Ty>, result: &Ty) -> bool {
    let (Some(Ty::Tuple(actual)), Ty::Tuple(expected)) = (actual, result) else {
        return false;
    };
    actual.len() == 2
        && expected.len() == 2
        && actual.iter().zip(expected).all(|(actual, expected)| {
            let Ty::Con(expected) = expected else {
                return false;
            };
            if expected.indexed_origin.is_some() {
                return false;
            }
            match actual {
                Ty::Con(actual) => actual == expected,
                Ty::App(head, args) if args.is_empty() => {
                    matches!(head.as_ref(), Ty::Con(actual) if actual == expected)
                }
                _ => false,
            }
        })
}

/// Local checked Return ownership and payload shape, without interpreting a
/// return or constructing an executable/proof model. In particular Never is
/// the exit expression's type, not the type of the value being returned.
fn checked_return_payloads(
    function: &MirFunction,
    parse: &mesh_parser::Parse,
    typeck: &mesh_typeck::TypeckResult,
    owner: MirSourceId,
    result: &Ty,
) -> Vec<Span> {
    use mesh_codegen::mir::MirType;
    use mesh_parser::ast::expr::ReturnExpr;

    assert_eq!(function.return_type, MirType::Ptr);
    let tree = parse.tree();
    let mut returns = Vec::new();
    for expression in function.body.descendants() {
        let MirExpr::Return(payload, _) = expression else {
            continue;
        };
        let location = expression.source_span().expect("checked Return source");
        assert_eq!(location.file, owner);
        let mut source = tree
            .syntax()
            .descendants()
            .filter_map(ReturnExpr::cast)
            .filter(|ret| {
                let range = ret.syntax().text_range();
                u32::from(range.start()) == location.span.start
                    && u32::from(range.end()) == location.span.end
            });
        let ret = source.next().expect("exact Return source expression");
        assert!(source.next().is_none());
        assert_eq!(
            typeck.types.get(&ret.syntax().text_range()),
            Some(&Ty::Never)
        );
        let value = ret.value().expect("explicit Return payload");
        let range = value.syntax().text_range();
        let actual = typeck.types.get(&range);
        assert!(
            checked_return_payload_matches(actual, result),
            "checked Return payload type {actual:?} does not match declared {result:?}"
        );
        assert!(
            payload
                .descendants()
                .iter()
                .any(|expr| expr.source_span().is_some_and(|at| {
                    at.file == owner
                        && at.span.start == u32::from(range.start())
                        && at.span.end == u32::from(range.end())
                })),
            "checked payload must retain the actual Return operand source"
        );
        // The checked contextual binding already enforces this exact native
        // representation; inspect its payload without treating Never as data.
        let mut value = payload.as_ref();
        while let MirExpr::Let { body, .. } = value {
            value = body;
        }
        assert!(matches!(value.ty(), MirType::Ptr | MirType::Tuple(_)));
        returns.push(location.span);
    }
    returns.sort_by_key(|span| span.start);
    returns
}

#[test]
fn authentic_assess_checked_return_payload_and_law_continuation_boundary() {
    let fixture = Fixture::new(None);
    let law = fixture.assess();
    assert_eq!(law.entry.requirement_digest, ASSESS);
    assert!(law.proof.is_none());
    let Ty::Fun(_, result) = &law.signature else {
        panic!("checked assess signature");
    };
    let Ty::Tuple(parts) = result.as_ref() else {
        panic!("checked assess tuple result");
    };
    assert!(
        matches!(parts.as_slice(), [Ty::Con(state), Ty::Con(decision)]
        if state.name == "ProjectState" && decision.name == "QuotaDecision")
    );
    let index = fixture
        .project
        .compilation_order
        .iter()
        .position(|id| *id == law.module_id)
        .unwrap();
    let actual = lowered_function(&fixture.modules[index], &law.symbol).unwrap();
    let owner = law.module_id.0 as usize;
    with_checked_contextual_law(
        law,
        law.context.as_ref().unwrap(),
        &fixture.project,
        &fixture.checked,
        &fixture.modules,
        &fixture.signatures,
        |session, _, expected| {
            assert!(session.definitions().is_empty());
            let implementation = checked_return_payloads(
                actual,
                &fixture.project.module_parses[owner],
                &fixture.checked.typeck[owner],
                MirSourceId(owner),
                result,
            );
            assert_eq!(implementation.len(), 2);
            let source = &fixture.project.module_sources[owner];
            assert!(
                source[implementation[0].start as usize..implementation[0].end as usize]
                    .starts_with("return (ProjectState")
            );
            assert!(
                source[implementation[1].start as usize..implementation[1].end as usize]
                    .starts_with("return (current,")
            );
            let reference = checked_return_payloads(
                expected,
                &law.expected,
                &law.expected_types,
                MirSourceId(fixture.project.module_parses.len()),
                result,
            );
            assert_eq!(reference.len(), 1);
            // In the original expected law, the taken Return exits before the
            // later observed-state/denial continuation. It is not a tail
            // value that can be substituted into an ordinary expression.
            let tail = law
                .expected
                .tree()
                .fn_defs()
                .next()
                .unwrap()
                .body()
                .unwrap()
                .tail_expr()
                .unwrap();
            assert!(u32::from(tail.syntax().text_range().start()) > reference[0].end);
            assert!(session.definitions().is_empty());
            Ok(())
        },
    )
    .unwrap();
}

#[test]
fn authentic_assess_return_payload_representation_is_exact() {
    use mesh_typeck::ty::TyCon;

    let state = Ty::Con(TyCon::new("ProjectState"));
    let decision = Ty::Con(TyCon::new("QuotaDecision"));
    let empty = |head: &Ty| Ty::App(Box::new(head.clone()), vec![]);
    let tuple = |state: Ty, decision: Ty| Ty::Tuple(vec![state, decision]);
    let expected = tuple(state.clone(), decision.clone());
    for actual in [
        expected.clone(),
        tuple(empty(&state), empty(&decision)), // exact observed first failure
        tuple(empty(&state), decision.clone()),
        tuple(state.clone(), empty(&decision)),
    ] {
        assert!(
            checked_return_payload_matches(Some(&actual), &expected),
            "{actual:?}"
        );
    }
    let mut different_origin = TyCon::new("ProjectState");
    different_origin.indexed_origin = Some(std::sync::Arc::new("other-owner".into()));
    let indexed = Ty::Con(different_origin);
    for actual in [
        Ty::Never,
        state.clone(),
        Ty::Tuple(vec![]),
        Ty::Tuple(vec![state.clone()]),
        Ty::Tuple(vec![state.clone(), decision.clone(), decision.clone()]),
        tuple(decision.clone(), state.clone()),
        tuple(Ty::Con(TyCon::new("OtherState")), decision.clone()),
        tuple(state.clone(), empty(&Ty::Con(TyCon::new("OtherDecision")))),
        tuple(indexed.clone(), decision.clone()),
        tuple(empty(&indexed), decision.clone()),
        tuple(
            Ty::App(Box::new(state.clone()), vec![Ty::int()]),
            decision.clone(),
        ),
        tuple(
            state.clone(),
            Ty::App(Box::new(decision.clone()), vec![Ty::int()]),
        ),
        tuple(empty(&empty(&state)), decision.clone()),
        tuple(empty(&Ty::Never), decision.clone()),
        tuple(Ty::Never, decision.clone()),
        tuple(state.clone(), Ty::Never),
    ] {
        assert!(
            !checked_return_payload_matches(Some(&actual), &expected),
            "{actual:?}"
        );
    }
    // The expected side is the original bare non-indexed declaration, not
    // a second inferred shape or an indexed/unknown constructor registry.
    assert!(!checked_return_payload_matches(None, &expected));
    let indexed = tuple(indexed, decision.clone());
    assert!(!checked_return_payload_matches(Some(&indexed), &indexed));
    assert!(!checked_return_payload_matches(
        Some(&expected),
        &tuple(empty(&state), decision)
    ));
}

#[test]
fn authentic_assess_checked_flow_stops_at_reference_return_bearing_match() {
    let fixture = Fixture::new(None);
    let law = fixture.assess();
    assert_eq!(law.entry.requirement_digest, ASSESS);
    with_checked_contextual_law(
        law,
        law.context.as_ref().unwrap(),
        &fixture.project,
        &fixture.checked,
        &fixture.modules,
        &fixture.signatures,
        |session, checked, expected| {
            // The original reference's destructuring let lowers to a match
            // enclosing its non-tail Return. It is not in this first flow slice.
            assert!(expected
                .body
                .descendants()
                .iter()
                .any(|expression| matches!(expression, MirExpr::Match { .. })
                    && expression
                        .descendants()
                        .iter()
                        .any(|child| matches!(child, MirExpr::Return(..)))));
            let error = guarded_probe::extract_flow(session, checked, ASSESS)
                .err()
                .expect("no executable aggregate assess model");
            assert!(
                error.reason.starts_with("expected expression:"),
                "{}",
                error.reason
            );
            assert!(
                error.reason.contains("Return-bearing match"),
                "{}",
                error.reason
            );
            let actual = session
                .definitions()
                .iter()
                .find(|definition| {
                    definition
                        .checked_source
                        .as_ref()
                        .is_some_and(|source| source.name == "assess")
                })
                .expect("typed implementation completed before reference refusal");
            use verify_proof::model::{ModelType, NominalKind, ProbeFlow, TermKind};
            let ModelType::Tuple(parts) = &actual.result else {
                panic!("actual assess result is not a tuple")
            };
            let [ModelType::Nominal(state), ModelType::Nominal(decision)] = parts.as_slice() else {
                panic!("actual assess tuple must contain the two checked nominal results")
            };
            assert_eq!(state.head.name, "ProjectState");
            assert_eq!(decision.head.name, "QuotaDecision");
            assert!(state.kind == NominalKind::Struct && decision.kind == NominalKind::Sum);
            assert!(state.arguments.is_empty() && decision.arguments.is_empty());
            let TermKind::ProbeFunctionFlow(body) = &actual.body.kind else {
                panic!("actual assess has no checked flow body")
            };
            let mut steps = vec![body.as_ref()];
            let mut exits = 0;
            while let Some(step) = steps.pop() {
                match step {
                    ProbeFlow::Return(payload) => {
                        assert!(payload.ty == actual.result);
                        exits += 1;
                    }
                    ProbeFlow::Select(_, yes, no) => steps.extend([yes.as_ref(), no.as_ref()]),
                    ProbeFlow::Let(_, _, body) => steps.push(body.as_ref()),
                    ProbeFlow::Block(block) => steps.extend(block),
                    ProbeFlow::Value(_) | ProbeFlow::Unit => {}
                }
            }
            assert_eq!(exits, 2);
            assert!(session.canonical_digest(&[]).is_err());
            assert!(session.project_model_digest(&[]).is_err());
            assert!(session.admit_contextual_result(checked).is_err());
            Ok(())
        },
    )
    .unwrap();
}

#[test]
fn authentic_assess_checked_tuple_flow_stops_at_sum_value_boundary() {
    use mesh_codegen::mir::{MirPattern, MirType};
    use verify_proof::model::{DefinitionScope, ModelType, NominalKind, ProbeFlow, TermKind};
    let fixture = Fixture::new(None);
    let law = fixture.assess();
    assert_eq!(law.entry.requirement_digest, ASSESS);
    with_checked_contextual_law(law, law.context.as_ref().unwrap(), &fixture.project,
        &fixture.checked, &fixture.modules, &fixture.signatures, |session, checked, expected| {
            // Identify the genuine lowered reference destructure, not a
            // substitute fixture or a match guessed from a source name.
            let destructures: Vec<_> = expected.body.descendants().into_iter().filter_map(|expr| {
                let MirExpr::Match { scrutinee, arms, .. } = expr else { return None };
                let [arm] = arms.as_slice() else { return None };
                let MirPattern::Tuple(fields) = &arm.pattern else { return None };
                let [MirPattern::Var(day, MirType::Int), MirPattern::Var(used, MirType::Int)] = fields.as_slice() else { return None };
                (day == "day" && used == "used" && arm.guard.is_none() && matches!(scrutinee.as_ref(), MirExpr::If { .. }) && arm.body.descendants().iter().any(|node| matches!(node, MirExpr::Return(..)))).then_some(expr)
            }).collect();
            assert_eq!(destructures.len(), 1);
            let error = guarded_probe::extract_tuple_flow(session, checked, ASSESS).err().expect("no executable sum result observer");
            assert_eq!(error.reason, "guarded tuple flow has no concrete sum value for `QuotaDecision`");
            let actual = session.definitions().iter().find(|def| def.scope == DefinitionScope::Project && def.checked_source.as_ref().is_some_and(|source| source.name == "assess")).expect("typed actual assess");
            let reference = session.definitions().iter().find(|def| def.scope == DefinitionScope::StandaloneLaw).expect("typed independent reference assess");
            assert!(actual.result == reference.result && actual.params == reference.params);
            let ModelType::Tuple(parts) = &actual.result else { panic!("assess tuple result required") };
            let [ModelType::Nominal(state), ModelType::Nominal(decision)] = parts.as_slice() else { panic!("assess exact ordered nominal tuple required") };
            assert!(state.head.name == "ProjectState" && state.kind == NominalKind::Struct);
            assert!(decision.head.name == "QuotaDecision" && decision.kind == NominalKind::Sum);
            for (definition, expected_exits, expected_captures) in [(actual, 2, 0), (reference, 1, 1)] {
                let TermKind::ProbeFunctionFlow(body) = &definition.body.kind else { panic!("typed checked body required") };
                let mut steps = vec![body.as_ref()];
                let mut exits = 0;
                let mut captures = 0;
                while let Some(step) = steps.pop() {
                    match step {
                        ProbeFlow::Return(payload) => { assert!(payload.ty == definition.result); exits += 1; }
                        ProbeFlow::Select(_, yes, no) => steps.extend([yes.as_ref(), no.as_ref()]),
                        ProbeFlow::Let(captured, subject, body) => {
                            if matches!(&subject.ty, ModelType::Tuple(parts) if parts.as_slice() == [ModelType::Int, ModelType::Int]) && matches!(&subject.kind, TermKind::If(..)) {
                                // One eager subject, then the two ordered
                                // checked lexical bindings in its continuation.
                                let ProbeFlow::Let(first, first_term, rest) = body.as_ref() else { panic!("missing day binding") };
                                let ProbeFlow::Let(second, second_term, _) = rest.as_ref() else { panic!("missing used binding") };
                                assert_ne!(first, second);
                                for (index, (id, term)) in [(first, first_term), (second, second_term)].into_iter().enumerate() {
                                    assert_ne!(id, captured);
                                    assert!(term.ty == ModelType::Int);
                                    let TermKind::TupleField(tuple, position) = &term.kind else { panic!("expected ordered checked projection") };
                                    assert_eq!(*position, index);
                                    assert!(tuple.ty == subject.ty);
                                    assert!(matches!(&tuple.kind, TermKind::Local(local) if local == captured));
                                }
                                captures += 1;
                            }
                            steps.push(body.as_ref());
                        }
                        ProbeFlow::Block(block) => steps.extend(block),
                        ProbeFlow::Value(_) | ProbeFlow::Unit => {}
                    }
                }
                assert_eq!(exits, expected_exits);
                assert_eq!(captures, expected_captures);
            }
            assert!(session.canonical_digest(&[]).is_err());
            assert!(session.project_model_digest(&[]).is_err());
            assert!(session.admit_contextual_result(checked).is_err());
            Ok(())
        }).unwrap();
}

fn authentic_decision(tag: usize, payload: Vec<Value>) -> probe::Value {
    let retry = vec![(Some("retry_after_seconds".into()), Sort::Int)];
    probe::Value::Sum(
        probe::Sum {
            package: "bind-ingestquota".into(),
            module: "IngestQuota".into(),
            name: "QuotaDecision".into(),
            variants: vec![
                probe::Variant {
                    name: "Admitted".into(),
                    fields: vec![],
                },
                probe::Variant {
                    name: "RateLimited".into(),
                    fields: retry.clone(),
                },
                probe::Variant {
                    name: "DailyQuotaExceeded".into(),
                    fields: retry,
                },
            ],
        },
        tag,
        payload,
    )
}

fn authentic_assess_sum_model(fixture: &Fixture) -> probe::Model {
    let law = fixture.assess();
    assert_eq!(law.entry.requirement_digest, ASSESS);
    with_checked_contextual_law(
        law,
        law.context.as_ref().unwrap(),
        &fixture.project,
        &fixture.checked,
        &fixture.modules,
        &fixture.signatures,
        |session, binding, _| {
            let model = guarded_probe::extract_sum_flow(session, binding, ASSESS)?;
            use verify_proof::model::{DefinitionScope, TermKind};
            let actual = session
                .definitions()
                .iter()
                .find(|def| {
                    def.scope == DefinitionScope::Project
                        && def
                            .checked_source
                            .as_ref()
                            .is_some_and(|s| s.name == "assess")
                })
                .expect("actual checked assess root");
            let reference = session
                .definitions()
                .iter()
                .find(|def| def.scope == DefinitionScope::StandaloneLaw)
                .expect("independent checked assess root");
            assert!(actual.result == reference.result && actual.params == reference.params);
            assert!(matches!(&actual.body.kind, TermKind::ProbeFunctionFlow(_)));
            assert!(matches!(
                &reference.body.kind,
                TermKind::ProbeFunctionFlow(_)
            ));
            assert!(session.canonical_digest(&[]).is_err());
            assert!(session.project_model_digest(&[]).is_err());
            assert!(session.admit_contextual_result(binding).is_err());
            Ok(model)
        },
    )
    .unwrap()
}

#[test]
fn authentic_assess_checked_sum_flow_observes_selected_constructor_and_state() {
    // The original fixture and all bound requirements are reauthenticated.
    // These are finite concrete observations, never a transition proof.
    let fixture = Fixture::new(None);
    let model = authentic_assess_sum_model(&fixture);
    let state = |credit, stamp, day, used| {
        record(
            "ProjectState",
            &["credit", "monotonic_ns", "utc_day", "used_bytes"],
            &[credit, stamp, day, used],
        )
    };
    let args = |rate, credit, used, unix_ms, stamp, bytes| {
        [
            record(
                "ProjectLimits",
                &["bytes_per_second", "burst_bytes", "daily_bytes"],
                &[rate, 2, 10],
            ),
            state(credit, 0, 0, used),
            record("QuotaTime", &["unix_ms", "monotonic_ns"], &[unix_ms, stamp]),
            probe::Value::Scalar(Value::Int(bytes)),
        ]
    };
    for (input, expected) in [
        (
            args(4, 1_000_000_000, 0, 0, 0, 1),
            probe::Value::Tuple(vec![state(0, 0, 0, 1), authentic_decision(0, vec![])]),
        ),
        (
            args(4, 0, 0, 0, 0, 1),
            probe::Value::Tuple(vec![
                state(0, 0, 0, 0),
                authentic_decision(1, vec![Value::Int(1)]),
            ]),
        ),
        (
            args(4, 1_000_000_000, 10, 0, 0, 1),
            probe::Value::Tuple(vec![
                state(1_000_000_000, 0, 0, 10),
                authentic_decision(2, vec![Value::Int(86_400)]),
            ]),
        ),
        (
            args(4, 0, 10, 86_400_000, 250_000_000, 1),
            probe::Value::Tuple(vec![
                state(0, 250_000_000, 1, 1),
                authentic_decision(0, vec![]),
            ]),
        ),
    ] {
        assert_eq!(
            model.observe(model.identity(), &input),
            Ok(probe::Observation::Compared {
                actual: expected.clone(),
                expected
            })
        );
    }
    // Zero rate is outside the actual bound premise, not an invented value.
    assert_eq!(
        model.observe(model.identity(), &args(0, 0, 0, 0, 0, 1)),
        Ok(probe::Observation::OutsideDomain)
    );

    // Change only the implementation's actual selected constructor, not the
    // required reference or its payload. Both variants have identical ABI.
    let edited = Fixture::new(Some((
        "DailyQuotaExceeded(max_value(round_up(until_midnight_ms, 1_000), rate_wait_seconds)))",
        "RateLimited(max_value(round_up(until_midnight_ms, 1_000), rate_wait_seconds)))",
    )));
    let changed = authentic_assess_sum_model(&edited);
    assert_eq!(model.identity().requirement, changed.identity().requirement);
    assert_ne!(model.identity().model, changed.identity().model);
    let input = args(4, 1_000_000_000, 10, 0, 0, 1);
    assert_eq!(
        changed.observe(model.identity(), &input),
        Err(probe::Error::StaleIdentity)
    );
    let observed = state(1_000_000_000, 0, 0, 10);
    assert_eq!(
        changed.observe(changed.identity(), &input),
        Ok(probe::Observation::Compared {
            actual: probe::Value::Tuple(vec![
                observed.clone(),
                authentic_decision(1, vec![Value::Int(86_400)])
            ]),
            expected: probe::Value::Tuple(vec![
                observed,
                authentic_decision(2, vec![Value::Int(86_400)])
            ]),
        })
    );
}
