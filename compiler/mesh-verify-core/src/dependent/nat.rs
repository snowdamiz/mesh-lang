//! Primitive mathematical Nat dependent elimination.
use super::*;
use Node::*;

impl Kernel<'_> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn infer_nat_elimination(
        &mut self,
        kind: Elimination,
        motive_sort: u8,
        motive: &Expr,
        subject: &Expr,
        zero: &Expr,
        succ: &Expr,
        ctx: &mut Context,
        depth: usize,
    ) -> Result<Expr, CheckError> {
        if motive_sort >= MAX_SORT {
            return Err(CheckError::UniverseLimit);
        }
        let nat_ty = self.build(Nat, depth)?;
        let sort = self.build(Sort(motive_sort), depth)?;
        let motive_ty = self.build(Pi(nat_ty.clone(), sort), depth)?;
        self.sort_of(&motive_ty, ctx, depth + 1)?;
        self.check(motive, &motive_ty, ctx, depth + 1)?;
        self.check(subject, &nat_ty, ctx, depth + 1)?;
        let zero_lit = self.build(NatLit(0), depth)?;
        let zero_ty = self.build(App(motive.clone(), zero_lit), depth)?;
        self.check(zero, &zero_ty, ctx, depth + 1)?;

        // In the predecessor scope, the successor branch concludes
        // M(succ p); induction adds exactly one hypothesis M(p).
        let m = self.shift(motive, 1, 0, depth + 1)?;
        let pred = self.build(Local(0), depth)?;
        let next = self.build(Prim(Primitive::NatSucc, vec![pred.clone()]), depth)?;
        let mut target = self.build(App(m.clone(), next), depth)?;
        if kind == Elimination::Induction {
            let ih = self.build(App(m, pred), depth)?;
            target = self.shift(&target, 1, 0, depth + 1)?;
            target = self.build(Pi(ih, target), depth)?;
        }
        let succ_ty = self.build(Pi(nat_ty, target), depth)?;
        self.sort_of(&succ_ty, ctx, depth + 1)?;
        self.check(succ, &succ_ty, ctx, depth + 1)?;
        self.build(App(motive.clone(), subject.clone()), depth)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn reduce_nat_elimination(
        &mut self,
        kind: Elimination,
        motive_sort: u8,
        motive: &Expr,
        subject: &Expr,
        zero: &Expr,
        succ: &Expr,
        depth: usize,
    ) -> Result<(bool, Expr), CheckError> {
        let subject = self.whnf(subject, depth + 1)?;
        let make = |subject: Expr| NatEliminate {
            kind,
            motive_sort,
            motive: motive.clone(),
            subject,
            zero: zero.clone(),
            succ: succ.clone(),
        };
        let pred = match subject.node() {
            NatLit(0) => return Ok((true, zero.clone())),
            NatLit(n) => self.build(NatLit(n - 1), depth)?,
            Prim(Primitive::NatSucc, args) if args.len() == 1 => args[0].clone(),
            _ => return Ok((false, self.build(make(subject), depth)?)),
        };
        let branch = self.build(App(succ.clone(), pred.clone()), depth)?;
        let result = if kind == Elimination::Induction {
            let ih = self.build(make(pred), depth)?;
            self.build(App(branch, ih), depth)?
        } else {
            branch
        };
        Ok((true, result))
    }
}
