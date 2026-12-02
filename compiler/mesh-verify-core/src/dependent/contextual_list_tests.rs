//! Non-admitted, closed semantic checks using the existing dependent kernel.
//! The projection carrier deliberately is not the authentic ScanInput type.
//! These closed equalities exercise ordinary inductive terms and both checkers;
//! they do not authorize extraction, universal definedness or replay of a law.
//! Missing denotes an undefined computation, not a Mesh return value; even
//! two missing outcomes cannot establish equality of actual law results.
//! A future source adapter must bind the exact nominal field and logical list
//! (including a view's length), justify representable length/index arithmetic,
//! and preserve eager failure versus selected-branch failure. Returning an
//! Int may require evidence of presence under a checked premise on both bodies;
//! record size is not an implicit premise. Full nominal/Bytes/closure and
//! authored proof/replay support remain separate.

use super::*;
use crate::dependent_independent::{check_declarations, IndependentDependentError};

fn int(value: i64) -> Expr {
    e(IntLit(value as u64))
}

struct ListDomain {
    declarations: Vec<Declaration>,
    list: GlobalId,
    nil: GlobalId,
    cons: GlobalId,
    outcome: GlobalId,
    missing: GlobalId,
    present: GlobalId,
    carrier: GlobalId,
    construct: GlobalId,
    other: GlobalId,
    other_construct: GlobalId,
    project: GlobalId,
    length: GlobalId,
    get: GlobalId,
}

impl ListDomain {
    fn new() -> Self {
        // Reuse the existing structural List A family, not a second list
        // evaluator or a pointer-shaped representation.
        let lists = list_family();
        let list = lists.id;
        let nil = lists.constructors[0].id;
        let cons = lists.constructors[1].id;
        let (outcome, missing, present) = (id(240, 0), id(240, 1), id(240, 2));
        let (carrier, construct) = (id(240, 3), id(240, 4));
        let (other, other_construct) = (id(241, 3), id(241, 4));
        let (project, length, get) = (id(240, 5), id(240, 6), id(240, 7));
        let li = family_app(list, [e(Int)]);
        let result = family_app(outcome, [e(Int)]);
        let absent = family_app(missing, [e(Int)]);
        let present_int = |v| family_app(present, [e(Int), v]);
        let lookup = pi(e(Int), result.clone());
        let outcome_decl = Declaration::Inductive(InductiveFamily {
            id: outcome,
            parameters: vec![sort(1)],
            indices: vec![],
            sort: 1,
            constructors: vec![
                Constructor {
                    id: missing,
                    fields: vec![],
                    result: family_app(outcome, [local(0)]),
                },
                Constructor {
                    id: present,
                    fields: vec![local(0)],
                    result: family_app(outcome, [local(1)]),
                },
            ],
        });
        // Synthetic two-field carrier: the size field is independent of the
        // structural list. This is not a projection of a fabricated ScanInput.
        let carrier_decl = |family, constructor| {
            Declaration::Inductive(InductiveFamily {
                id: family,
                parameters: vec![],
                indices: vec![],
                sort: 1,
                constructors: vec![Constructor {
                    id: constructor,
                    fields: vec![li.clone(), e(Int)],
                    result: global(family),
                }],
            })
        };
        let projection = Declaration::Definition {
            id: project,
            ty: pi(global(carrier), li.clone()),
            body: lam(
                global(carrier),
                eliminate(
                    carrier,
                    Elimination::Case,
                    1,
                    lam(global(carrier), li.clone()),
                    local(0),
                    vec![lam(li.clone(), lam(e(Int), local(1)))],
                ),
            ),
        };
        let length_decl = Declaration::Definition {
            id: length,
            ty: pi(li.clone(), e(Int)),
            body: lam(
                li.clone(),
                eliminate(
                    list,
                    Elimination::Induction,
                    1,
                    lam(li.clone(), e(Int)),
                    local(0),
                    vec![
                        int(0),
                        lam(
                            e(Int),
                            lam(
                                li.clone(),
                                lam(e(Int), prim(Primitive::IntAdd, vec![local(0), int(1)])),
                            ),
                        ),
                    ],
                ),
            ),
        };
        // Structural induction produces a function of the signed index.
        // In the cons body: index, recursive function, tail, head (innermost
        // first). Negative indices never enter the decrement branch.
        let step = bool_eliminate(
            1,
            lam(e(Bool), result.clone()),
            prim(Primitive::IntLt, vec![local(0), int(0)]),
            bool_eliminate(
                1,
                lam(e(Bool), result.clone()),
                prim(Primitive::IntEq, vec![local(0), int(0)]),
                app(local(1), prim(Primitive::IntSub, vec![local(0), int(1)])),
                present_int(local(3)),
            ),
            absent.clone(),
        );
        let get_decl = Declaration::Definition {
            id: get,
            ty: pi(li.clone(), lookup.clone()),
            body: lam(
                li.clone(),
                eliminate(
                    list,
                    Elimination::Induction,
                    1,
                    lam(li.clone(), lookup.clone()),
                    local(0),
                    vec![
                        lam(e(Int), absent),
                        lam(e(Int), lam(li.clone(), lam(lookup, lam(e(Int), step)))),
                    ],
                ),
            ),
        };
        Self {
            declarations: vec![
                Declaration::Inductive(lists),
                outcome_decl,
                carrier_decl(carrier, construct),
                carrier_decl(other, other_construct),
                projection,
                length_decl,
                get_decl,
            ],
            list,
            nil,
            cons,
            outcome,
            missing,
            present,
            carrier,
            construct,
            other,
            other_construct,
            project,
            length,
            get,
        }
    }

    fn list_type(&self, element: Expr) -> Expr {
        family_app(self.list, [element])
    }

    fn list_value(&self, items: &[i64]) -> Expr {
        items
            .iter()
            .rev()
            .fold(family_app(self.nil, [e(Int)]), |tail, value| {
                family_app(self.cons, [e(Int), int(*value), tail])
            })
    }

    fn outcome_type(&self, element: Expr) -> Expr {
        family_app(self.outcome, [element])
    }

    fn missing(&self, element: Expr) -> Expr {
        family_app(self.missing, [element])
    }

    fn present(&self, element: Expr, value: Expr) -> Expr {
        family_app(self.present, [element, value])
    }

    fn projection(&self, items: &[i64], size: i64) -> Expr {
        let subject = family_app(self.construct, [self.list_value(items), int(size)]);
        app(global(self.project), subject)
    }

    fn lookup(&self, list: Expr, index: i64) -> Expr {
        apps(global(self.get), [list, int(index)])
    }

    fn defined(&self, value: Expr) -> Expr {
        eliminate(
            self.outcome,
            Elimination::Case,
            1,
            lam(self.outcome_type(e(Int)), e(Bool)),
            value,
            vec![bool_lit(false), lam(e(Int), bool_lit(true))],
        )
    }

    fn index_domain(&self, list: Expr, index: i64) -> Expr {
        let length = app(global(self.length), list);
        prim(
            Primitive::BoolAnd,
            vec![
                prim(Primitive::IntLe, vec![int(0), int(index)]),
                prim(Primitive::IntLt, vec![int(index), length]),
            ],
        )
    }

    // These helpers take closed outcome terms. Explicit case analysis, rather
    // than an ordinary core let/application that could erase an unused value,
    // represents which source computations must be defined.
    fn required_then(&self, first: Expr, second: Expr) -> Expr {
        let ty = self.outcome_type(e(Int));
        eliminate(
            self.outcome,
            Elimination::Case,
            1,
            lam(ty.clone(), ty),
            first,
            vec![self.missing(e(Int)), lam(e(Int), second)],
        )
    }

    fn selected(&self, guard: Expr, yes: Expr, no: Expr) -> Expr {
        let ty = self.outcome_type(e(Int));
        eliminate(
            self.outcome,
            Elimination::Case,
            1,
            lam(self.outcome_type(e(Bool)), ty.clone()),
            guard,
            vec![
                self.missing(e(Int)),
                lam(
                    e(Bool),
                    bool_eliminate(1, lam(e(Bool), ty), local(0), no, yes),
                ),
            ],
        )
    }

    fn expect(&self, ty: Expr, actual: Expr, expected: Expr) {
        let mut declarations = self.declarations.clone();
        declarations.push(Declaration::Theorem {
            id: id(240, 8),
            proposition: eq(ty.clone(), actual, expected.clone()),
            evidence: refl(ty, expected),
        });
        check_environment(&declarations, &mut budget()).unwrap();
        check_declarations(&declarations).unwrap();
    }

    fn reject(&self, declaration: Declaration) {
        let mut declarations = self.declarations.clone();
        declarations.push(declaration);
        let bad = id(240, 8);
        assert_eq!(
            check_environment(&declarations, &mut budget()).err(),
            Some(CheckError::InDeclaration(
                bad,
                Box::new(CheckError::TypeMismatch)
            ))
        );
        assert_eq!(
            check_declarations(&declarations).err(),
            Some(IndependentDependentError::InDeclaration(
                bad,
                Box::new(IndependentDependentError::TypeMismatch)
            ))
        );
    }
}

#[test]
fn contextual_list_projection_and_signed_lookup_domain() {
    let model = ListDomain::new();
    for (items, size, index, result) in [
        (&[][..], 2, 0, None),
        (&[0, -7][..], 0, 0, Some(0)),
        (&[0, -7][..], 1, 1, Some(-7)),
        (&[0, -7][..], 99, 2, None),
        (&[0, -7][..], 2, -1, None),
        (&[0, -7][..], 2, i64::MIN, None),
        (&[0, -7][..], 2, i64::MAX, None),
    ] {
        let field = model.projection(items, size);
        model.expect(
            model.list_type(e(Int)),
            field.clone(),
            model.list_value(items),
        );
        model.expect(
            e(Int),
            app(global(model.length), field.clone()),
            int(items.len() as i64),
        );
        let get = model.lookup(field.clone(), index);
        let expected = match result {
            Some(value) => model.present(e(Int), int(value)),
            None => model.missing(e(Int)),
        };
        model.expect(model.outcome_type(e(Int)), get.clone(), expected);
        model.expect(
            e(Bool),
            model.defined(get.clone()),
            bool_lit(result.is_some()),
        );
        model.expect(
            e(Bool),
            model.index_domain(field, index),
            model.defined(get),
        );
    }
}

#[test]
fn contextual_list_required_and_selected_definedness() {
    let model = ListDomain::new();
    let good = model.lookup(model.list_value(&[7]), 0);
    let bad = model.lookup(model.list_value(&[7]), 1);
    let yes = model.present(e(Bool), bool_lit(true));
    let no = model.present(e(Bool), bool_lit(false));
    let absent = model.missing(e(Int));
    let seven = model.present(e(Int), int(7));
    for (term, expected) in [
        (
            model.required_then(bad.clone(), good.clone()),
            absent.clone(),
        ),
        (
            model.required_then(good.clone(), bad.clone()),
            absent.clone(),
        ),
        (
            model.required_then(good.clone(), good.clone()),
            seven.clone(),
        ),
        (
            model.selected(yes.clone(), good.clone(), bad.clone()),
            seven.clone(),
        ),
        (model.selected(no.clone(), bad.clone(), good.clone()), seven),
        (
            model.selected(yes, bad.clone(), good.clone()),
            absent.clone(),
        ),
        (model.selected(no, good.clone(), bad), absent.clone()),
        (
            model.selected(model.missing(e(Bool)), good.clone(), good),
            absent,
        ),
    ] {
        model.expect(model.outcome_type(e(Int)), term, expected);
    }
}

#[test]
fn contextual_list_rejects_wrong_owner_element_and_default() {
    let model = ListDomain::new();
    let wrong_owner = family_app(model.other_construct, [model.list_value(&[0]), int(1)]);
    model.expect(
        global(model.other),
        wrong_owner.clone(),
        wrong_owner.clone(),
    );
    model.reject(Declaration::Definition {
        id: id(240, 8),
        ty: model.list_type(e(Int)),
        body: app(global(model.project), wrong_owner),
    });
    let bool_list = family_app(
        model.cons,
        [e(Bool), bool_lit(false), family_app(model.nil, [e(Bool)])],
    );
    model.expect(
        model.list_type(e(Bool)),
        bool_list.clone(),
        bool_list.clone(),
    );
    model.reject(Declaration::Definition {
        id: id(240, 8),
        ty: global(model.carrier),
        body: family_app(model.construct, [bool_list.clone(), int(1)]),
    });
    model.reject(Declaration::Definition {
        id: id(240, 8),
        ty: model.outcome_type(e(Int)),
        body: apps(global(model.get), [bool_list, int(0)]),
    });
    model.reject(Declaration::Definition {
        id: id(240, 8),
        ty: model.outcome_type(e(Int)),
        body: apps(global(model.get), [model.list_value(&[0]), bool_lit(false)]),
    });
    let ty = model.outcome_type(e(Int));
    let fabricated = model.present(e(Int), int(0));
    model.reject(Declaration::Theorem {
        id: id(240, 8),
        proposition: eq(
            ty.clone(),
            model.lookup(model.list_value(&[]), 0),
            fabricated.clone(),
        ),
        evidence: refl(ty, fabricated),
    });
}
