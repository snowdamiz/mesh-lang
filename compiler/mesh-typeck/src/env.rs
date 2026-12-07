//! Type environment with scope stack.
//!
//! The type environment maps variable names to their type schemes. It uses
//! a scope stack (Vec of HashMaps) so that entering a new scope (function,
//! block, let binding) pushes a new frame, and leaving pops it. Lookups
//! search from the innermost scope outward.

use rowan::TextRange;
use rustc_hash::FxHashMap;

use crate::ty::{Scheme, Ty};
use crate::{FunctionReference, TestAssertion};

/// Identity of a function's signature and its sidecar. A definition is
/// identified by its declaration, an import by the exporting module and
/// exported symbol (not the name it happens to have in this scope).
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) enum FunctionConstraintKey {
    Definition(TextRange),
    Import { module_path: String, export: String },
}

pub(crate) struct Binding {
    pub scheme: Scheme,
    pub function: Option<FunctionReference>,
    pub let_definition: Option<TextRange>,
    pub constraint_key: Option<FunctionConstraintKey>,
}

impl Binding {
    pub(crate) fn plain(scheme: Scheme) -> Self {
        Self {
            scheme,
            function: None,
            let_definition: None,
            constraint_key: None,
        }
    }

    pub(crate) fn imported(
        scheme: Scheme,
        name: &str,
        constraint_key: Option<FunctionConstraintKey>,
    ) -> Self {
        Self {
            scheme,
            function: Some(FunctionReference::Imported(name.to_string())),
            let_definition: None,
            constraint_key,
        }
    }
}

/// A type environment: a stack of scopes mapping names to type schemes.
///
/// The stack grows as we enter nested scopes (functions, blocks) and shrinks
/// as we leave. Variable lookup searches from the top of the stack downward,
/// implementing lexical scoping.
pub struct TypeEnv {
    /// The scope stack. Index 0 is the outermost (global) scope.
    scopes: Vec<FxHashMap<String, Binding>>,
}

impl TypeEnv {
    /// Create a new type environment with one empty global scope.
    pub fn new() -> Self {
        Self::default()
    }

    /// Push a new empty scope onto the stack.
    pub fn push_scope(&mut self) {
        self.scopes.push(FxHashMap::default());
    }

    /// Pop the top scope from the stack.
    ///
    /// # Panics
    ///
    /// Panics if called when only the global scope remains.
    pub fn pop_scope(&mut self) {
        assert!(self.scopes.len() > 1, "cannot pop the global scope");
        self.scopes.pop();
    }

    /// Insert a name-scheme binding into the current (topmost) scope.
    pub fn insert(&mut self, name: String, scheme: Scheme) {
        self.insert_binding(name, scheme, None, None);
    }

    pub(crate) fn insert_test_assertion(&mut self, assertion: TestAssertion, scheme: Scheme) {
        self.insert_binding(
            assertion.name().into(),
            scheme,
            Some(FunctionReference::TestAssertion(assertion)),
            None,
        );
    }

    pub(crate) fn insert_function_definition(
        &mut self,
        name: String,
        scheme: Scheme,
        declaration: TextRange,
    ) {
        let function = (self.depth() == 1).then(|| FunctionReference::Defined(name.clone()));
        self.insert_entry(
            name,
            Binding {
                scheme,
                function,
                let_definition: None,
                constraint_key: Some(FunctionConstraintKey::Definition(declaration)),
            },
        );
    }

    pub(crate) fn insert_binding(
        &mut self,
        name: String,
        scheme: Scheme,
        function: Option<FunctionReference>,
        let_definition: Option<TextRange>,
    ) {
        self.insert_entry(
            name,
            Binding {
                scheme,
                function,
                let_definition,
                constraint_key: None,
            },
        );
    }

    pub(crate) fn insert_entry(&mut self, name: String, binding: Binding) {
        self.scopes
            .last_mut()
            .expect("scope stack should never be empty")
            .insert(name, binding);
    }

    /// Look up a name, searching from the innermost scope outward.
    ///
    /// Returns the type scheme if found, or `None` if the name is not
    /// in any scope.
    pub fn lookup(&self, name: &str) -> Option<&Scheme> {
        self.binding(name).map(|binding| &binding.scheme)
    }

    pub(crate) fn binding(&self, name: &str) -> Option<&Binding> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    pub(crate) fn update_function_definition_scheme(
        &mut self,
        name: &str,
        declaration: TextRange,
        expected_ty: &Ty,
        scheme: Scheme,
    ) {
        if let Some(binding) = self
            .scopes
            .iter_mut()
            .rev()
            .find_map(|scope| scope.get_mut(name))
            .filter(|binding| {
                binding.constraint_key == Some(FunctionConstraintKey::Definition(declaration))
                    && binding.scheme.ty == *expected_ty
            })
        {
            binding.scheme = scheme;
        }
    }

    /// Whether `name` is bound in a scope inside the global one (a local
    /// variable or parameter).
    pub fn is_local(&self, name: &str) -> bool {
        self.scopes[1..]
            .iter()
            .any(|scope| scope.contains_key(name))
    }

    /// The arities of `name` when it is bound only as overloads
    /// (`name__1`, `name__2`, ...), in increasing order.
    pub fn overload_arities(&self, name: &str) -> Vec<usize> {
        let prefix = format!("{name}__");
        let mut arities: Vec<usize> = self
            .scopes
            .iter()
            .flat_map(|scope| scope.keys())
            .filter_map(|key| key.strip_prefix(&prefix)?.parse().ok())
            .collect();
        arities.sort_unstable();
        arities.dedup();
        arities
    }

    /// Every bound name, in every scope.
    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.scopes.iter().flat_map(|scope| scope.keys())
    }

    /// Every binding in every scope.
    pub fn schemes(&self) -> impl Iterator<Item = &Scheme> {
        self.scopes
            .iter()
            .flat_map(|scope| scope.values().map(|binding| &binding.scheme))
    }

    /// Number of scopes on the stack.
    pub fn depth(&self) -> usize {
        self.scopes.len()
    }

    /// Pop the scopes above the first `depth`.
    pub fn truncate(&mut self, depth: usize) {
        self.scopes.truncate(depth);
    }
}

impl Default for TypeEnv {
    fn default() -> Self {
        TypeEnv {
            scopes: vec![FxHashMap::default()],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ty::{Scheme, Ty};

    #[test]
    fn lookup_in_current_scope() {
        let mut env = TypeEnv::new();
        env.insert("x".into(), Scheme::mono(Ty::int()));

        assert!(env.lookup("x").is_some());
        assert!(env.lookup("y").is_none());
    }

    #[test]
    fn lookup_in_outer_scope() {
        let mut env = TypeEnv::new();
        env.insert("x".into(), Scheme::mono(Ty::int()));

        env.push_scope();
        // x should still be visible from the outer scope.
        assert!(env.lookup("x").is_some());
    }

    #[test]
    fn shadowing() {
        let mut env = TypeEnv::new();
        env.insert("x".into(), Scheme::mono(Ty::int()));

        env.push_scope();
        env.insert("x".into(), Scheme::mono(Ty::string()));

        // Inner scope x should shadow outer.
        let scheme = env.lookup("x").unwrap();
        assert_eq!(scheme.ty, Ty::string());

        env.pop_scope();
        // After popping, outer x is visible again.
        let scheme = env.lookup("x").unwrap();
        assert_eq!(scheme.ty, Ty::int());
    }

    #[test]
    fn recursive_scheme_update_respects_the_resolved_definition() {
        let mut env = TypeEnv::new();
        let definition = TextRange::new(0.into(), 10.into());
        let other = TextRange::new(20.into(), 30.into());
        let original = Ty::int();
        let refined = Ty::fun(vec![Ty::int()], Ty::int());
        env.insert_function_definition("f".into(), Scheme::mono(original.clone()), definition);
        env.push_scope();
        env.insert_function_definition("f".into(), Scheme::mono(original.clone()), other);
        env.update_function_definition_scheme(
            "f",
            definition,
            &original,
            Scheme::mono(refined.clone()),
        );
        assert_eq!(env.lookup("f").unwrap().ty, original);
        env.pop_scope();
        assert_eq!(env.lookup("f").unwrap().ty, original);
        env.update_function_definition_scheme(
            "f",
            definition,
            &Ty::string(),
            Scheme::mono(refined.clone()),
        );
        assert_eq!(env.lookup("f").unwrap().ty, original);
        env.update_function_definition_scheme(
            "f",
            definition,
            &original,
            Scheme::mono(refined.clone()),
        );
        assert_eq!(env.lookup("f").unwrap().ty, refined);
        assert_eq!(
            env.binding("f").unwrap().constraint_key,
            Some(FunctionConstraintKey::Definition(definition))
        );
    }

    #[test]
    fn scope_cleanup() {
        let mut env = TypeEnv::new();
        env.push_scope();
        env.insert("y".into(), Scheme::mono(Ty::bool()));
        assert!(env.lookup("y").is_some());

        env.pop_scope();
        // y should no longer be visible.
        assert!(env.lookup("y").is_none());
    }

    #[test]
    #[should_panic(expected = "cannot pop the global scope")]
    fn pop_global_scope_panics() {
        let mut env = TypeEnv::new();
        env.pop_scope(); // Should panic.
    }
}
