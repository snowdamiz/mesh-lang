use mesh_common::span::Span;
use mesh_diagnostics::wire::{DiagnosticWireError, SourceId, WireDiagnostic};
use mesh_diagnostics::{Applicability, Code, Diagnostic, Severity, SourceFile};
use serde_json::{json, Value};

type Sources = [(SourceId, SourceFile)];

fn project(
    diagnostic: &Diagnostic,
    sources: &Sources,
) -> Result<WireDiagnostic, DiagnosticWireError> {
    WireDiagnostic::project(diagnostic, |file| {
        sources
            .iter()
            .find(|(_, source)| source.path() == file.path() && source.text() == file.text())
            .map(|(id, _)| *id)
    })
}

fn parent_file(id: SourceId, sources: &Sources) -> Option<&SourceFile> {
    sources
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .map(|(_, file)| file)
}

fn round_trip(original: &Diagnostic, sources: &Sources, expected: Value) -> Diagnostic {
    let wire = project(original, sources).unwrap();
    let encoded = serde_json::to_string(&wire).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&encoded).unwrap(), expected);
    let decoded: WireDiagnostic = serde_json::from_str(&encoded).unwrap();
    let restored = decoded.restore(|id| parent_file(id, sources)).unwrap();
    assert_eq!(&restored, original);
    assert_eq!(restored.severity(), original.severity());
    assert_eq!(restored.repair(), original.repair());
    assert_eq!(project(&restored, sources).unwrap(), wire);

    // SourceFile equality only compares paths. Check that every explicit
    // reference actually shares the retained parent's exact text.
    for file in restored
        .file()
        .into_iter()
        .chain(restored.labels().iter().filter_map(|label| label.file()))
        .chain(restored.edits().iter().filter_map(|edit| edit.file()))
    {
        let parent = sources
            .iter()
            .find(|(_, candidate)| candidate.path() == file.path())
            .unwrap()
            .1
            .text()
            .unwrap();
        assert_eq!(file.text(), Some(parent));
        assert_eq!(file.text().unwrap().as_ptr(), parent.as_ptr());
    }
    restored
}

#[test]
fn unicode_byte_spans_keep_scalar_and_utf16_locations() {
    let text = "fn main() do\n  \"é🦀\" + cuont\nend\n";
    let file = SourceFile::new("src/main.mpl", text.to_owned());
    let sources = [(SourceId(3), SourceFile::new(file.path(), text.to_owned()))];
    let diagnostic =
        Diagnostic::in_file(Code::UnboundVariable, &file, "undefined variable `cuont`")
            .at(Span::new(26, 31), "not found in this scope")
            .with_label(Span::new(15, 23), "left operand")
            .with_repair("did you mean `count`?")
            .with_edit(Span::new(26, 31), "count", Applicability::MaybeIncorrect)
            .with_note("names are case-sensitive");

    let restored = round_trip(
        &diagnostic,
        &sources,
        json!({
            "code_id": "E0004",
            "message": "undefined variable `cuont`",
            "file": 3,
            "primary": {"kind":"span","span":{"start":26,"end":31},"label":"not found in this scope"},
            "labels": [{"file":null,"span":{"start":15,"end":23},"message":"left operand"}],
            "repair": "did you mean `count`?",
            "notes": ["names are case-sensitive"],
            "edits": [{"file":null,"span":{"start":26,"end":31},"replacement":"count","applicability":"maybe-incorrect"}]
        }),
    );
    assert_eq!(restored.line(), Some(2));
    assert_eq!(restored.col(), Some(10));
    let file = restored.file().unwrap();
    let span = restored.span().unwrap();
    assert_eq!(file.utf16_position(span.start), Some((1, 10)));
    assert_eq!(file.utf16_position(span.end), Some((1, 15)));
    assert_eq!(file.offset_of_utf16(1, 10), Some(26));
}

#[test]
fn explicit_and_primary_relative_sources_survive_in_order() {
    let main = SourceFile::new("src/main.mpl", "fn area() = 2\nfn size() = area()\n");
    let geo = SourceFile::new("src/geo.mpl", "pub fn area() = 1\n");
    let sources = [
        (
            SourceId(4),
            SourceFile::new(main.path(), main.text().unwrap().to_owned()),
        ),
        (
            SourceId(9),
            SourceFile::new(geo.path(), geo.text().unwrap().to_owned()),
        ),
    ];
    let diagnostic =
        Diagnostic::in_file(Code::DuplicateDefinition, &main, "`area` is defined twice")
            .at(Span::new(3, 7), "defined again here")
            .with_label_in(&geo, Span::new(7, 11), "first defined here")
            .with_label(Span::new(26, 30), "used here")
            .with_edit(Span::new(0, 14), "", Applicability::MachineApplicable)
            .with_edit_in(
                &geo,
                Span::new(7, 11),
                "measure",
                Applicability::MaybeIncorrect,
            )
            .with_note("each module's names are one namespace")
            .with_note("rename duplicate declarations");

    round_trip(
        &diagnostic,
        &sources,
        json!({
            "code_id":"E0068",
            "message":"`area` is defined twice",
            "file":4,
            "primary":{"kind":"span","span":{"start":3,"end":7},"label":"defined again here"},
            "labels":[
                {"file":9,"span":{"start":7,"end":11},"message":"first defined here"},
                {"file":null,"span":{"start":26,"end":30},"message":"used here"}
            ],
            "repair":null,
            "notes":["each module's names are one namespace","rename duplicate declarations"],
            "edits":[
                {"file":null,"span":{"start":0,"end":14},"replacement":"","applicability":"machine-applicable"},
                {"file":9,"span":{"start":7,"end":11},"replacement":"measure","applicability":"maybe-incorrect"}
            ]
        }),
    );
}

#[test]
fn whole_file_unlabeled_span_and_line_observations_remain_distinct() {
    let file = SourceFile::new("src/main.mpl", "fn main() do\n  let x = 1\nend\n");
    let sources = [(SourceId(0), file.clone())];

    let whole = Diagnostic::in_file(Code::RedundantArm, &file, "this arm is unreachable");
    let restored = round_trip(
        &whole,
        &sources,
        json!({
            "code_id":"W0001", "message":"this arm is unreachable", "file":0,
            "primary":null, "labels":[], "repair":null, "notes":[], "edits":[]
        }),
    );
    assert_eq!(restored.severity(), Severity::Warning);
    assert_eq!(restored.line(), None);
    assert_eq!(restored.repair(), Code::RedundantArm.info().repair);

    let unlabeled = whole.at(Span::new(15, 18), "");
    let restored = round_trip(
        &unlabeled,
        &sources,
        json!({
            "code_id":"W0001", "message":"this arm is unreachable", "file":0,
            "primary":{"kind":"span","span":{"start":15,"end":18},"label":null},
            "labels":[], "repair":null, "notes":[], "edits":[]
        }),
    );
    assert_eq!(restored.primary_label(), None);
    assert_eq!(restored.span(), Some(Span::new(15, 18)));

    let line = Diagnostic::at_line(Code::TypeMismatch, file, 2, "expected String, found Int");
    for col in [None, Some(7)] {
        let diagnostic = match col {
            Some(col) => line.clone().at_column(col),
            None => line.clone(),
        };
        let restored = round_trip(
            &diagnostic,
            &sources,
            json!({
                "code_id":"E0001","message":"expected String, found Int","file":0,
                "primary":{"kind":"line","line":2,"col":col},
                "labels":[],"repair":null,"notes":[],"edits":[]
            }),
        );
        assert_eq!(restored.span(), None);
        assert_eq!(restored.line(), Some(2));
        assert_eq!(restored.col(), col);
    }
}

#[test]
fn fileless_observations_are_not_primary_relative() {
    let diagnostic = Diagnostic::new(
        Code::ClusterDeclarationInvalid,
        "invalid cluster declaration",
    );
    let result = round_trip(
        &diagnostic,
        &[],
        json!({
            "code_id":"CFG0001","message":"invalid cluster declaration","file":null,
            "primary":null,"labels":[],"repair":null,"notes":[],"edits":[]
        }),
    );
    assert!(result.file().is_none());

    let text = "fn task() = 1\n";
    let file = SourceFile::new("src/task.mpl", text);
    let sources = [(SourceId(2), file.clone())];
    let diagnostic = diagnostic
        .with_label_in(&file, Span::new(3, 7), "private function")
        .with_edit_in(
            &file,
            Span::new(0, 0),
            "pub ",
            Applicability::MachineApplicable,
        );

    let result = round_trip(
        &diagnostic,
        &sources,
        json!({
            "code_id":"CFG0001","message":"invalid cluster declaration","file":null,
            "primary":null,
            "labels":[{"file":2,"span":{"start":3,"end":7},"message":"private function"}],
            "repair":null,"notes":[],
            "edits":[{"file":2,"span":{"start":0,"end":0},"replacement":"pub ","applicability":"machine-applicable"}]
        }),
    );
    assert!(result.file().is_none());
    assert_eq!(result.labels()[0].file(), Some(&file));
    assert_eq!(result.edits()[0].file(), Some(&file));
}

#[test]
fn ordinary_uncaptured_sources_leave_the_value_incomplete() {
    let file = SourceFile::new("src/main.mpl", "fn area() = 2\n");
    let geo = SourceFile::new("src/geo.mpl", "pub fn area() = 1\n");
    let diagnostic =
        Diagnostic::in_file(Code::DuplicateDefinition, &file, "`area` is defined twice")
            .at(Span::new(3, 7), "defined again here");
    let main_only = [(SourceId(1), file.clone())];
    assert_eq!(
        project(&diagnostic, &[]),
        Err(DiagnosticWireError::MissingSourceCorrespondence),
    );
    let diagnostic = diagnostic.with_label_in(&geo, Span::new(7, 11), "first defined here");
    assert_eq!(
        project(&diagnostic, &main_only),
        Err(DiagnosticWireError::MissingSourceCorrespondence),
    );
    let sources = [(SourceId(1), file), (SourceId(2), geo.clone())];
    let wire = project(&diagnostic, &sources).unwrap();
    assert_eq!(
        wire.restore(|id| parent_file(id, &main_only)),
        Err(DiagnosticWireError::UnknownSourceId(SourceId(2))),
    );

    let edit_only = Diagnostic::new(Code::DuplicateDefinition, "`area` is defined twice")
        .with_edit_in(
            &geo,
            Span::new(7, 11),
            "measure",
            Applicability::MachineApplicable,
        );
    assert_eq!(
        project(&edit_only, &main_only),
        Err(DiagnosticWireError::MissingSourceCorrespondence),
    );
    let wire = project(&edit_only, &sources).unwrap();
    assert_eq!(
        wire.restore(|id| parent_file(id, &main_only)),
        Err(DiagnosticWireError::UnknownSourceId(SourceId(2))),
    );

    let unread = Diagnostic::at_line(
        Code::TypeMismatch,
        SourceFile::unread("src/main.mpl"),
        2,
        "expected String, found Int",
    );
    assert_eq!(
        project(&unread, &main_only),
        Err(DiagnosticWireError::UnreadSource),
    );
}
