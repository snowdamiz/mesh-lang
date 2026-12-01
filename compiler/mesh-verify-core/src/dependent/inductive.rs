//! Checked single-family declarations and their dependent eliminators.
use super::*;

pub(super) struct FamilyInfo {
    parameters: usize,
    indices: usize,
    sort: u8,
    constructors: Vec<ConstructorInfo>,
}

impl FamilyInfo {
    pub(super) fn is_scalar_false(&self) -> bool {
        self.sort == 0 && self.parameters == 0 && self.indices == 0 && self.constructors.is_empty()
    }
}

struct ConstructorInfo {
    id: GlobalId,
    fields: usize,
    recursive: Vec<usize>,
}

pub(super) fn check_family(
    env: &mut CheckedEnv,
    family: &InductiveFamily,
    budget: &mut Budget,
    nodes: &mut usize,
    certificate_elements: &mut usize,
) -> Result<(), CheckError> {
    let p = family.parameters.len();
    let i = family.indices.len();
    if p.saturating_add(i) > MAX_TELESCOPE
        || family.constructors.len() > MAX_CONSTRUCTORS
        || env
            .globals
            .len()
            .saturating_add(1)
            .saturating_add(family.constructors.len())
            > MAX_DECLARATIONS
    {
        return Err(CheckError::SizeLimit);
    }
    if family.sort >= MAX_SORT {
        return Err(CheckError::UniverseLimit);
    }
    if env.globals.contains_key(&family.id) {
        return Err(CheckError::DuplicateGlobal(family.id));
    }

    // The arity is checked without any self reference in scope.
    let ty = {
        let mut k = Kernel { env, budget };
        let domains: Vec<_> = family
            .parameters
            .iter()
            .chain(&family.indices)
            .cloned()
            .collect();
        let end = k.build(Node::Sort(family.sort), 0)?;
        let ty = k.pi_over(&domains, end, 0)?;
        account_env_expr(nodes, certificate_elements, &ty)?;
        k.sort_of(&ty, &mut Vec::new(), 0)?;
        ty
    };
    // Only the arity is provisionally visible throughout constructor checks.
    // Neither constructors nor elimination for this family are visible yet.
    // Constructor checking has read-only access to the provisional environment.
    // Commit constructors and family metadata only on success; otherwise
    // remove the fresh arity (the duplicate check above ensures no old entry
    // can be overwritten or removed).
    env.globals.insert(family.id, Entry { ty, body: None });
    match check_constructors(env, family, budget, nodes, certificate_elements) {
        Ok((info, pending)) => {
            env.globals.extend(pending);
            env.families.insert(family.id, info);
            Ok(())
        }
        Err(cause) => {
            env.globals.remove(&family.id);
            Err(cause)
        }
    }
}

fn check_constructors(
    env: &CheckedEnv,
    family: &InductiveFamily,
    budget: &mut Budget,
    nodes: &mut usize,
    certificate_elements: &mut usize,
) -> Result<(FamilyInfo, BTreeMap<GlobalId, Entry>), CheckError> {
    let p = family.parameters.len();
    let i = family.indices.len();
    let mut info = FamilyInfo {
        parameters: p,
        indices: i,
        sort: family.sort,
        constructors: vec![],
    };
    let mut pending = BTreeMap::new();
    for ctor in &family.constructors {
        budget.tick(0)?;
        if env.globals.contains_key(&ctor.id) || pending.contains_key(&ctor.id) {
            return Err(CheckError::DuplicateGlobal(ctor.id));
        }
        let n = ctor.fields.len();
        if p.saturating_add(n) > MAX_TELESCOPE {
            return Err(CheckError::SizeLimit);
        }
        let result = (|| {
            let mut k = Kernel { env, budget };
            let mut ctx = family.parameters.clone();
            let mut recursive = Vec::new();
            for (j, field) in ctor.fields.iter().enumerate() {
                k.budget.tick(0)?;
                if k.mentions_family(field, family.id, 0)? {
                    // A recursive field must be literally F params indices.
                    // No occurrence in an argument (including an index).
                    let args = k.family_args(field, family.id, p + i, 0).map_err(|e| {
                        if e == CheckError::InvalidFamilyApplication {
                            CheckError::NonPositiveOccurrence
                        } else {
                            e
                        }
                    })?;
                    k.uniform_args(&args, family.id, p, j, 0)?;
                    recursive.push(j);
                }
                let sort = k.sort_of(field, &mut ctx, 0)?;
                if family.sort != 0 && sort > family.sort {
                    return Err(CheckError::FieldUniverse);
                }
                ctx.push(field.clone());
            }
            let args = k.family_args(&ctor.result, family.id, p + i, 0)?;
            k.uniform_args(&args, family.id, p, n, 0)?;
            if k.sort_of(&ctor.result, &mut ctx, 0)? != family.sort {
                return Err(CheckError::InvalidFamilyApplication);
            }
            let ty = k.pi_over(&ctx, ctor.result.clone(), 0)?;
            account_env_expr(nodes, certificate_elements, &ty)?;
            k.sort_of(&ty, &mut Vec::new(), 0)?;
            Ok((ty, recursive))
        })();
        let (ty, recursive) =
            result.map_err(|e| CheckError::InDeclaration(ctor.id, Box::new(e)))?;
        pending.insert(ctor.id, Entry { ty, body: None });
        info.constructors.push(ConstructorInfo {
            id: ctor.id,
            fields: n,
            recursive,
        });
    }
    Ok((info, pending))
}

impl Kernel<'_> {
    fn pi_over(
        &mut self,
        domains: &[Expr],
        mut result: Expr,
        depth: usize,
    ) -> Result<Expr, CheckError> {
        for domain in domains.iter().rev() {
            result = self.build(Node::Pi(domain.clone(), result), depth)?;
        }
        Ok(result)
    }

    fn apply_all(
        &mut self,
        mut head: Expr,
        args: &[Expr],
        depth: usize,
    ) -> Result<Expr, CheckError> {
        for arg in args {
            head = self.build(Node::App(head, arg.clone()), depth)?;
        }
        Ok(head)
    }

    fn spine(&mut self, expr: &Expr, depth: usize) -> Result<(Expr, Vec<Expr>), CheckError> {
        let mut head = expr;
        let mut args = Vec::new();
        while let Node::App(fun, arg) = head.node() {
            self.budget.tick(depth)?;
            args.push(arg.clone());
            head = fun;
        }
        args.reverse();
        Ok((head.clone(), args))
    }

    fn family_args(
        &mut self,
        expr: &Expr,
        family: GlobalId,
        arity: usize,
        depth: usize,
    ) -> Result<Vec<Expr>, CheckError> {
        let (head, args) = self.spine(expr, depth)?;
        if !matches!(head.node(), Node::Global(id) if *id == family) || args.len() != arity {
            return Err(CheckError::InvalidFamilyApplication);
        }
        Ok(args)
    }

    fn mentions_family(
        &mut self,
        expr: &Expr,
        family: GlobalId,
        depth: usize,
    ) -> Result<bool, CheckError> {
        self.budget.tick(depth)?;
        if matches!(expr.node(), Node::Global(id) if *id == family)
            || matches!(expr.node(), Node::Eliminate { family: id, .. } if *id == family)
        {
            return Ok(true);
        }
        for child in expr.node().children() {
            if self.mentions_family(child, family, depth + 1)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn uniform_args(
        &mut self,
        args: &[Expr],
        family: GlobalId,
        parameters: usize,
        fields: usize,
        depth: usize,
    ) -> Result<(), CheckError> {
        for (j, arg) in args.iter().enumerate() {
            self.budget.tick(depth)?;
            if j < parameters {
                let expected = (parameters + fields - 1 - j) as u32;
                if !matches!(arg.node(), Node::Local(i) if *i == expected) {
                    return Err(CheckError::NonUniformParameters);
                }
            } else if self.mentions_family(arg, family, depth + 1)? {
                return Err(CheckError::NonPositiveOccurrence);
            }
        }
        Ok(())
    }

    fn instantiate_parameters(
        &mut self,
        id: GlobalId,
        parameters: &[Expr],
        depth: usize,
    ) -> Result<Expr, CheckError> {
        let mut ty = self
            .env
            .globals
            .get(&id)
            .ok_or(CheckError::UnknownGlobal(id))?
            .ty
            .clone();
        for arg in parameters {
            let Node::Pi(_, body) = ty.node() else {
                return Err(CheckError::InvalidFamilyApplication);
            };
            ty = self.subst(body, arg, 0, depth + 1)?;
        }
        Ok(ty)
    }

    fn peel(
        &mut self,
        mut ty: Expr,
        count: usize,
        depth: usize,
    ) -> Result<(Vec<Expr>, Expr), CheckError> {
        let mut domains = Vec::with_capacity(count);
        for _ in 0..count {
            self.budget.tick(depth)?;
            let Node::Pi(domain, body) = ty.node() else {
                return Err(CheckError::InvalidFamilyApplication);
            };
            domains.push(domain.clone());
            ty = body.clone();
        }
        Ok((domains, ty))
    }

    fn shifted_args(
        &mut self,
        args: &[Expr],
        amount: usize,
        depth: usize,
    ) -> Result<Vec<Expr>, CheckError> {
        args.iter()
            .map(|a| self.shift(a, amount as u32, 0, depth + 1))
            .collect()
    }

    fn locals(&mut self, count: usize, depth: usize) -> Result<Vec<Expr>, CheckError> {
        (0..count)
            .rev()
            .map(|j| self.build(Node::Local(j as u32), depth))
            .collect()
    }

    fn motive_at(
        &mut self,
        motive: Expr,
        indices: &[Expr],
        subject: Expr,
        depth: usize,
    ) -> Result<Expr, CheckError> {
        let applied = self.apply_all(motive, indices, depth)?;
        self.build(Node::App(applied, subject), depth)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn infer_elimination(
        &mut self,
        family: GlobalId,
        kind: Elimination,
        motive_sort: u8,
        motive: &Expr,
        subject: &Expr,
        branches: &[Expr],
        ctx: &mut Context,
        depth: usize,
    ) -> Result<Expr, CheckError> {
        self.budget.tick(depth)?;
        let info = self
            .env
            .families
            .get(&family)
            .ok_or(CheckError::UnknownFamily(family))?;
        if motive_sort >= MAX_SORT {
            return Err(CheckError::UniverseLimit);
        }
        // Empty Prop families have no introduction rule, so elimination
        // into any permitted universe needs no branches. This depends on
        // checked family metadata, not on a claimed impossible index or a
        // caller-supplied empty branch list for an inhabited family.
        if info.sort == 0 && motive_sort != 0 && !info.constructors.is_empty() {
            return Err(CheckError::PropElimination);
        }
        if branches.len() != info.constructors.len() {
            return Err(CheckError::BranchCount);
        }
        let subject_ty = self.infer(subject, ctx, depth + 1)?;
        let subject_ty = self.whnf(&subject_ty, depth + 1)?;
        let args = self.family_args(&subject_ty, family, info.parameters + info.indices, depth)?;
        let (parameters, indices) = args.split_at(info.parameters);

        // Motive : Π indices, F parameters indices -> Sort(motive_sort).
        let arity = self.instantiate_parameters(family, parameters, depth)?;
        let (mut domains, _) = self.peel(arity, info.indices, depth)?;
        let mut general_args = self.shifted_args(parameters, info.indices, depth)?;
        general_args.extend(self.locals(info.indices, depth)?);
        let head = self.build(Node::Global(family), depth)?;
        domains.push(self.apply_all(head, &general_args, depth)?);
        let sort = self.build(Node::Sort(motive_sort), depth)?;
        let motive_ty = self.pi_over(&domains, sort, depth)?;
        self.sort_of(&motive_ty, ctx, depth + 1)?;
        self.check(motive, &motive_ty, ctx, depth + 1)?;

        // Branch : Π fields, Π recursive IHs, motive result_indices (C params fields).
        // All IHs come AFTER all fields, in recursive field order.
        for (ctor, branch) in info.constructors.iter().zip(branches) {
            self.budget.tick(depth)?;
            let ty = self.instantiate_parameters(ctor.id, parameters, depth)?;
            let (mut fields, result) = self.peel(ty, ctor.fields, depth)?;
            let result_args =
                self.family_args(&result, family, info.parameters + info.indices, depth)?;
            let mut ctor_args = self.shifted_args(parameters, ctor.fields, depth)?;
            ctor_args.extend(self.locals(ctor.fields, depth)?);
            let head = self.build(Node::Global(ctor.id), depth)?;
            let constructed = self.apply_all(head, &ctor_args, depth)?;
            let shifted_motive = self.shift(motive, ctor.fields as u32, 0, depth + 1)?;
            let mut target = self.motive_at(
                shifted_motive.clone(),
                &result_args[info.parameters..],
                constructed,
                depth,
            )?;
            if kind == Elimination::Induction {
                for (h, &j) in ctor.recursive.iter().enumerate() {
                    // Field domain originally scoped before its own binder.
                    let field_ty =
                        self.shift(&fields[j], (ctor.fields - j) as u32, 0, depth + 1)?;
                    let field_args =
                        self.family_args(&field_ty, family, info.parameters + info.indices, depth)?;
                    let field = self.build(Node::Local((ctor.fields - 1 - j) as u32), depth)?;
                    let ih = self.motive_at(
                        shifted_motive.clone(),
                        &field_args[info.parameters..],
                        field,
                        depth,
                    )?;
                    fields.push(self.shift(&ih, h as u32, 0, depth + 1)?);
                }
                target = self.shift(&target, ctor.recursive.len() as u32, 0, depth + 1)?;
            }
            let branch_ty = self.pi_over(&fields, target, depth)?;
            self.sort_of(&branch_ty, ctx, depth + 1)?;
            self.check(branch, &branch_ty, ctx, depth + 1)?;
        }
        self.motive_at(motive.clone(), indices, subject.clone(), depth)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn reduce_elimination(
        &mut self,
        family: GlobalId,
        kind: Elimination,
        motive_sort: u8,
        motive: &Expr,
        subject: &Expr,
        branches: &[Expr],
        depth: usize,
    ) -> Result<(bool, Expr), CheckError> {
        self.budget.tick(depth)?;
        let info = self
            .env
            .families
            .get(&family)
            .ok_or(CheckError::UnknownFamily(family))?;
        let subject = self.whnf(subject, depth + 1)?;
        let (head, args) = self.spine(&subject, depth)?;
        let make = |subject: Expr| Node::Eliminate {
            family,
            kind,
            motive_sort,
            motive: motive.clone(),
            subject,
            branches: branches.to_vec(),
        };
        for (j, ctor) in info.constructors.iter().enumerate() {
            self.budget.tick(depth)?;
            if matches!(head.node(), Node::Global(id) if *id == ctor.id)
                && args.len() == info.parameters + ctor.fields
            {
                let fields = &args[info.parameters..];
                let branch = branches.get(j).ok_or(CheckError::BranchCount)?;
                let mut term = self.apply_all(branch.clone(), fields, depth)?;
                if kind == Elimination::Induction {
                    for &k in &ctor.recursive {
                        let ih = self.build(make(fields[k].clone()), depth)?;
                        term = self.build(Node::App(term, ih), depth)?;
                    }
                }
                return Ok((true, term));
            }
        }
        Ok((false, self.build(make(subject), depth)?))
    }
}

impl CheckedEnv {
    /// Validate an outer-to-inner telescope, then infer open syntax. The
    /// resulting type is syntax in the same scope, not a closed checked handle.
    pub fn infer_open(
        &self,
        telescope: &[Expr],
        expr: &Expr,
        budget: &mut Budget,
    ) -> Result<Expr, CheckError> {
        let mut k = Kernel { env: self, budget };
        let mut ctx = k.validate_context(telescope)?;
        k.infer(expr, &mut ctx, 0)
    }

    /// Check an open expression in a validated telescope before weak-head
    /// reduction. The result is syntax in the same scope, not proof evidence.
    pub fn whnf_open(
        &self,
        telescope: &[Expr],
        expr: &Expr,
        budget: &mut Budget,
    ) -> Result<Expr, CheckError> {
        let mut k = Kernel { env: self, budget };
        let mut ctx = k.validate_context(telescope)?;
        k.infer(expr, &mut ctx, 0)?;
        k.whnf(expr, 0)
    }

    /// Check an open expression in a validated telescope before recursively
    /// normalizing it. The result is syntax in the same scope, not a new
    /// checked handle or an acceptance result for a theorem.
    pub fn normalize_open(
        &self,
        telescope: &[Expr],
        expr: &Expr,
        budget: &mut Budget,
    ) -> Result<Expr, CheckError> {
        let mut k = Kernel { env: self, budget };
        let mut ctx = k.validate_context(telescope)?;
        k.infer(expr, &mut ctx, 0)?;
        k.normalize(expr, 0)
    }

    /// Both inputs and their types are checked in the supplied telescope
    /// before invoking conversion. Type mismatch is an error.
    pub fn convertible_open(
        &self,
        telescope: &[Expr],
        a: &Expr,
        b: &Expr,
        budget: &mut Budget,
    ) -> Result<bool, CheckError> {
        let mut k = Kernel { env: self, budget };
        let mut ctx = k.validate_context(telescope)?;
        let a_ty = k.infer(a, &mut ctx, 0)?;
        let b_ty = k.infer(b, &mut ctx, 0)?;
        if !k.convert(&a_ty, &b_ty, 0)? {
            return Err(CheckError::TypeMismatch);
        }
        k.convert(a, b, 0)
    }
}

impl Kernel<'_> {
    fn validate_context(&mut self, telescope: &[Expr]) -> Result<Context, CheckError> {
        if telescope.len() > MAX_TELESCOPE || telescope.len() >= self.budget.depth {
            return Err(CheckError::DepthLimit);
        }
        let mut ctx = Vec::new();
        let mut size = 0;
        let mut certificate_elements = 0;
        for domain in telescope {
            account_env_expr(&mut size, &mut certificate_elements, domain)?;
            self.sort_of(domain, &mut ctx, 0)?;
            ctx.push(domain.clone());
        }
        Ok(ctx)
    }
}
