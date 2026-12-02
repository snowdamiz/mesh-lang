//! Type environment with scope stack.
//!
//! The type environment maps variable names to their type schemes. It uses
//! a scope stack (Vec of HashMaps) so that entering a new scope (function,
//! block, let binding) pushes a new frame, and leaving pops it. Lookups
//! search from the innermost scope outward.

use rowan::TextRange;
use rustc_hash::FxHashMap;

use crate::ty::{Scheme, Ty};
use crate::FunctionReference;

pub(crate) struct Binding {
    pub scheme: Scheme,
    pub function: Option<FunctionReference>,
    pub let_definition: Option<TextRange>,
    pub lexical_definition: Option<TextRange>,
    builtin_list_namespace: bool,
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

    // The ordinary List constructor scheme remains unchanged. Only the
    // builtin registration path may attach namespace identity; every
    // ordinary insertion, even of an identical scheme, clears it.
    pub(crate) fn insert_builtin_list_namespace(&mut self) {
        self.insert("List".into(), Scheme::mono(Ty::list_untyped()));
        self.scopes
            .last_mut()
            .expect("scope stack should never be empty")
            .get_mut("List")
            .expect("just inserted builtin List")
            .builtin_list_namespace = true;
    }

    pub(crate) fn has_builtin_list_namespace(&self) -> bool {
        self.binding("List")
            .is_some_and(|binding| binding.builtin_list_namespace)
    }

    pub(crate) fn insert_function_definition(&mut self, name: String, scheme: Scheme) {
        let function = (self.depth() == 1).then(|| FunctionReference::Defined(name.clone()));
        self.insert_binding(name, scheme, function, None);
    }

    pub(crate) fn insert_binding(
        &mut self,
        name: String,
        scheme: Scheme,
        function: Option<FunctionReference>,
        let_definition: Option<TextRange>,
    ) {
        self.scopes
            .last_mut()
            .expect("scope stack should never be empty")
            .insert(
                name,
                Binding {
                    scheme,
                    function,
                    let_definition,
                    lexical_definition: None,
                    builtin_list_namespace: false,
                },
            );
    }

    // Only attach provenance to the binding just inserted in this scope.
    // Unsupported binding forms use the ordinary insert path and have no
    // lexical-definition identity.
    pub(crate) fn mark_lexical_definition(
        &mut self,
        name: &str,
        declaration: TextRange,
    ) -> Option<&Scheme> {
        let binding = self.scopes.last_mut()?.get_mut(name)?;
        binding.lexical_definition = Some(declaration);
        Some(&binding.scheme)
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

    pub(crate) fn lookup_mut(&mut self, name: &str) -> Option<&mut Scheme> {
        self.scopes
            .iter_mut()
            .rev()
            .find_map(|scope| scope.get_mut(name))
            .map(|binding| &mut binding.scheme)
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
    fn builtin_list_namespace_is_binding_identity_not_scheme_equality() {
        let mut env = TypeEnv::new();
        env.insert_builtin_list_namespace();
        assert!(env.has_builtin_list_namespace());
        assert_eq!(env.lookup("List").unwrap().ty, Ty::list_untyped());

        env.push_scope();
        env.insert("List".into(), Scheme::mono(Ty::list_untyped()));
        assert!(!env.has_builtin_list_namespace());
        env.pop_scope();
        assert!(env.has_builtin_list_namespace());

        env.insert("List".into(), Scheme::mono(Ty::list_untyped()));
        assert!(!env.has_builtin_list_namespace());
        assert_eq!(env.lookup("List").unwrap().ty, Ty::list_untyped());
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
