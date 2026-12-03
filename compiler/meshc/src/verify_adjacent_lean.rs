//! Held exact checked-source mathematical Lean prerequisite. This is not
//! a production proof artifact or a machine-division correspondence claim.
use super::*;
use mesh_verify_core::adjacent_reference::Request;
use std::fmt::Write as _;

const LEMMA: &str = include_str!("../../../proof/native-verification/AdjacentReference.lean");

#[derive(Debug, PartialEq, Eq)]
pub(super) struct LeanRequest {
    request: Request,
    source: String,
    theorems: Vec<String>,
    identity: String,
}

impl LeanRequest {
    pub(super) fn new(request: Request) -> Self {
        let [n, d] = request.parameter_order();
        // The digest is canonical lower-case hex from validated request
        // construction; never interpolate authored identifiers or text.
        let symbol = format!("mesh_adjacent_{}", request.identity());
        let mut source = LEMMA.to_owned();
        writeln!(
            source,
            "\ntheorem {symbol} (arg0 arg1 : Int) \
             (h0 : MeshAdjacentReference.signed arg0) \
             (h1 : MeshAdjacentReference.signed arg1) : \
             MeshAdjacentReference.Statement arg{n} arg{d} :=\n  \
             MeshAdjacentReference.guarded arg{n} arg{d} h{n} h{d}"
        )
        .unwrap();
        let theorems = vec![symbol, "mesh_adjacent_intrinsic".to_owned()];
        let mut hash = Sha256::new();
        hash.update(b"mesh-adjacent-lean-math-request-v1\0");
        hash.update(request.identity().as_bytes());
        hash.update((source.len() as u64).to_le_bytes());
        hash.update(source.as_bytes());
        for theorem in &theorems {
            hash.update((theorem.len() as u64).to_le_bytes());
            hash.update(theorem.as_bytes());
        }
        Self {
            request,
            source,
            theorems,
            identity: format!("{:x}", hash.finalize()),
        }
    }

    pub(super) fn source(&self) -> &str {
        &self.source
    }

    pub(super) fn check_fresh(&self, fresh: &Self) -> Result<(), verify_solver::EncodingError> {
        if self != fresh {
            return Err(verify_native::replay_error(
                "adjacent Lean request does not match fresh checked source",
            ));
        }
        Ok(())
    }

    /// Exercise the actual pinned Lean kernel, export, and independent
    /// ConLeche checker. The proof is not admitted to ordinary verify.
    pub(super) fn check_and_export(&self) -> Result<(), verify_solver::EncodingError> {
        let directory = tempfile::tempdir().unwrap();
        let emit = directory.path().join("proofs");
        verify_proof::check_artifact(
            self.source.clone(),
            &self.theorems,
            verify_proof::Settings {
                emit: Some(&emit),
                verdict: true,
            },
        )?;
        let mut checked_source = self.source.clone();
        for symbol in &self.theorems {
            writeln!(checked_source, "\n#print axioms {symbol}").unwrap();
        }
        let paths: Vec<_> = fs::read_dir(&emit)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(paths.len(), 2);
        let mut extensions = BTreeSet::new();
        for path in paths {
            let bytes = fs::read(&path).unwrap();
            let extension = path.extension().unwrap().to_str().unwrap();
            extensions.insert(extension.to_owned());
            assert!(!bytes.is_empty());
            assert_eq!(
                path.file_name().unwrap().to_str().unwrap(),
                format!("Proof_{:x}.{extension}", Sha256::digest(&bytes))
            );
            if extension == "lean" {
                assert_eq!(bytes, checked_source.as_bytes());
            }
        }
        assert_eq!(
            extensions,
            BTreeSet::from(["lean".to_owned(), "ndjson".to_owned()])
        );
        println!(
            "adjacent Lean mathematical request {} source-bound {}",
            self.identity,
            self.request.identity()
        );
        Ok(())
    }

    pub(super) fn reject_false_theorem(&self) {
        // A real semantic result mutation in the generated theorem's
        // definitions must fail at the Lean kernel, with no artifact.
        let bad = self
            .source
            .replacen("else 1 + (n - 1) / d", "else 2 + (n - 1) / d", 1);
        assert_ne!(bad, self.source);
        let directory = tempfile::tempdir().unwrap();
        let emit = directory.path().join("proofs");
        let error = verify_proof::check_artifact(
            bad,
            &self.theorems,
            verify_proof::Settings {
                emit: Some(&emit),
                verdict: true,
            },
        )
        .unwrap_err();
        assert_eq!(error.code, Code::ProofRejected);
        assert!(!emit.exists());
    }
}
