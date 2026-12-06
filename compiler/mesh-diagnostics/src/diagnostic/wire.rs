//! Owned diagnostic values for a same-version exchange over captured sources.
//! This is not the CLI rendering format or a publication eligibility check.

use super::{Applicability, Diagnostic, Primary};
use crate::{Code, SourceFile};
use mesh_common::span::Span;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::num::NonZeroU32;

/// An ID in the caller's request-local canonical source table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SourceId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireSpan {
    pub start: u32,
    pub end: u32,
}

impl From<Span> for WireSpan {
    fn from(span: Span) -> Self {
        Self {
            start: span.start,
            end: span.end,
        }
    }
}

impl WireSpan {
    fn restore(self) -> Result<Span, DiagnosticWireError> {
        if self.start > self.end {
            return Err(DiagnosticWireError::InvalidSpanOrder);
        }
        Ok(Span::new(self.start, self.end))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WirePrimary {
    Span {
        span: WireSpan,
        label: Option<String>,
    },
    Line {
        line: NonZeroU32,
        col: Option<NonZeroU32>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireLabel {
    /// None inherits the primary file, not a fileless label.
    pub file: Option<SourceId>,
    pub span: WireSpan,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireEdit {
    /// None inherits the primary file, not a fileless edit.
    pub file: Option<SourceId>,
    pub span: WireSpan,
    pub replacement: String,
    pub applicability: Applicability,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireDiagnostic {
    /// Exact catalog ID; severity is always obtained from that code.
    pub code_id: String,
    pub message: String,
    /// None is a genuinely fileless observation.
    pub file: Option<SourceId>,
    pub primary: Option<WirePrimary>,
    pub labels: Vec<WireLabel>,
    /// None selects the catalog default.
    pub repair: Option<String>,
    pub notes: Vec<String>,
    pub edits: Vec<WireEdit>,
}

/// The whole diagnostic value is unavailable; no substitute finding is made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiagnosticWireError {
    UnreadSource,
    MissingSourceCorrespondence,
    UnknownSourceId(SourceId),
    MissingPrimarySource,
    UnknownCode(String),
    EmptyRepair,
    InvalidSpanOrder,
}

impl WireDiagnostic {
    /// Project a diagnostic as it stands, without relocation or rendering.
    /// The caller resolves each explicit source by logical/canonical identity
    /// and exact text, not path-only SourceFile equality. No correspondence
    /// means the entire value is unavailable, not fileless.
    pub fn project(
        diagnostic: &Diagnostic,
        mut source_id: impl FnMut(&SourceFile) -> Option<SourceId>,
    ) -> Result<Self, DiagnosticWireError> {
        let file = project_file(diagnostic.file(), &mut source_id)?;
        let primary = diagnostic.primary.as_ref().map(|primary| match primary {
            Primary::Span { span, label } => WirePrimary::Span {
                span: (*span).into(),
                label: label.clone(),
            },
            Primary::Line { line, col } => WirePrimary::Line {
                line: *line,
                col: *col,
            },
        });
        let labels = diagnostic
            .labels()
            .iter()
            .map(|label| {
                Ok(WireLabel {
                    file: project_file(label.file(), &mut source_id)?,
                    span: label.span().into(),
                    message: label.message().to_owned(),
                })
            })
            .collect::<Result<Vec<_>, DiagnosticWireError>>()?;
        let edits = diagnostic
            .edits()
            .iter()
            .map(|edit| {
                Ok(WireEdit {
                    file: project_file(edit.file(), &mut source_id)?,
                    span: edit.span().into(),
                    replacement: edit.replacement().to_owned(),
                    applicability: edit.applicability(),
                })
            })
            .collect::<Result<Vec<_>, DiagnosticWireError>>()?;

        let repair = match &diagnostic.repair {
            Cow::Borrowed(repair) if *repair == diagnostic.code().info().repair => None,
            repair => Some(repair.to_string()),
        };
        Ok(Self {
            code_id: diagnostic.code().id().to_owned(),
            message: diagnostic.message().to_owned(),
            file,
            primary,
            labels,
            repair,
            notes: diagnostic.notes().to_vec(),
            edits,
        })
    }

    /// Restore against existing parent source handles. The lookup must return
    /// the retained canonical path and exact text for each ID. This preserves
    /// the diagnostic's raw locations; the caller still decides whether they
    /// are publishable. No disk reads or file reconstruction occur here.
    pub fn restore<'a>(
        self,
        mut resolve: impl FnMut(SourceId) -> Option<&'a SourceFile>,
    ) -> Result<Diagnostic, DiagnosticWireError> {
        let code = Code::all()
            .find(|code| code.id() == self.code_id)
            .ok_or(DiagnosticWireError::UnknownCode(self.code_id))?;
        let file = restore_file(self.file, &mut resolve)?.cloned();
        let mut diagnostic = Diagnostic::new(code, self.message);
        diagnostic.file = file;
        if let Some(primary) = self.primary {
            if diagnostic.file().is_none() {
                return Err(DiagnosticWireError::MissingPrimarySource);
            }
            diagnostic = match primary {
                WirePrimary::Span { span, label } => {
                    diagnostic.at(span.restore()?, label.unwrap_or_default())
                }
                WirePrimary::Line { line, col } => {
                    diagnostic.primary = Some(Primary::Line { line, col });
                    diagnostic
                }
            };
        }
        if let Some(repair) = self.repair {
            if repair.is_empty() {
                return Err(DiagnosticWireError::EmptyRepair);
            }
            diagnostic = diagnostic.with_repair(repair);
        }
        diagnostic.notes = self.notes;
        for label in self.labels {
            let span = label.span.restore()?;
            diagnostic = match restore_file(label.file, &mut resolve)? {
                Some(file) => diagnostic.with_label_in(file, span, label.message),
                None if diagnostic.file().is_some() => diagnostic.with_label(span, label.message),
                None => return Err(DiagnosticWireError::MissingPrimarySource),
            };
        }
        for edit in self.edits {
            let span = edit.span.restore()?;
            diagnostic = match restore_file(edit.file, &mut resolve)? {
                Some(file) => {
                    diagnostic.with_edit_in(file, span, edit.replacement, edit.applicability)
                }
                None if diagnostic.file().is_some() => {
                    diagnostic.with_edit(span, edit.replacement, edit.applicability)
                }
                None => return Err(DiagnosticWireError::MissingPrimarySource),
            };
        }
        Ok(diagnostic)
    }
}

fn project_file(
    file: Option<&SourceFile>,
    source_id: &mut impl FnMut(&SourceFile) -> Option<SourceId>,
) -> Result<Option<SourceId>, DiagnosticWireError> {
    file.map(|file| {
        if file.text().is_none() {
            return Err(DiagnosticWireError::UnreadSource);
        }
        source_id(file).ok_or(DiagnosticWireError::MissingSourceCorrespondence)
    })
    .transpose()
}

fn restore_file<'a>(
    id: Option<SourceId>,
    resolve: &mut impl FnMut(SourceId) -> Option<&'a SourceFile>,
) -> Result<Option<&'a SourceFile>, DiagnosticWireError> {
    id.map(|id| {
        let file = resolve(id).ok_or(DiagnosticWireError::UnknownSourceId(id))?;
        if file.text().is_none() {
            return Err(DiagnosticWireError::UnreadSource);
        }
        Ok(file)
    })
    .transpose()
}
