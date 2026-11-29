//! Restricted pure expression language for Workflow v2.
//!
//! Expressions are strictly typechecked against explicit inputs and closed record
//! schemas (no implicit coercions, no wall-clock access, no unknown fields,
//! sensitive-field leak protection) and evaluated within explicit step and memory budgets.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};

use serde::{Deserialize, Serialize};

use crate::v2::types::{
    RecordValue, SchemaId, SchemaRegistry, Type, TypeError, Value, ValueBudget, validate_value,
};

pub const V2_EXPR_SEMANTICS_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExprBudget {
    pub max_ast_depth: usize,
    pub max_ast_nodes: usize,
    pub max_steps: usize,
    pub max_memory_bytes: usize,
    pub max_branch_args: usize,
}

impl Default for ExprBudget {
    fn default() -> Self {
        Self {
            max_ast_depth: 16,
            max_ast_nodes: 256,
            max_steps: 10_000,
            max_memory_bytes: 128 * 1024,
            max_branch_args: 16,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CompileOptions {
    /// When `false` (default), expressions that project or propagate a field marked
    /// `sensitive: true` in a record schema or `TypeEnv` are rejected at compile time.
    pub allow_sensitive_output: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TypeEnv {
    pub bindings: BTreeMap<String, Type>,
    pub sensitive_vars: BTreeSet<String>,
}

impl TypeEnv {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, name: impl Into<String>, ty: Type) -> &mut Self {
        self.bindings.insert(name.into(), ty);
        self
    }

    pub fn insert_sensitive(&mut self, name: impl Into<String>, ty: Type) -> &mut Self {
        let name = name.into();
        self.sensitive_vars.insert(name.clone());
        self.bindings.insert(name, ty);
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EvalEnv {
    pub bindings: BTreeMap<String, Value>,
}

impl EvalEnv {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, name: impl Into<String>, value: Value) -> &mut Self {
        self.bindings.insert(name.into(), value);
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompareOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// Pure, restricted Workflow v2 expression AST.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    Literal {
        ty: Type,
        value: Value,
    },
    Var(String),
    Field {
        target: Box<Expr>,
        field: String,
    },
    IsSome(Box<Expr>),
    IsNone(Box<Expr>),
    MatchOption {
        value: Box<Expr>,
        some_var: String,
        some_branch: Box<Expr>,
        none_branch: Box<Expr>,
    },
    Coalesce {
        value: Box<Expr>,
        default: Box<Expr>,
    },
    Not(Box<Expr>),
    And(Vec<Expr>),
    Or(Vec<Expr>),
    If {
        condition: Box<Expr>,
        then_branch: Box<Expr>,
        else_branch: Box<Expr>,
    },
    Compare {
        op: CompareOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Len(Box<Expr>),
    IsEmpty(Box<Expr>),
    Any {
        list: Box<Expr>,
        item_var: String,
        predicate: Box<Expr>,
    },
    All {
        list: Box<Expr>,
        item_var: String,
        predicate: Box<Expr>,
    },
    Count {
        list: Box<Expr>,
        item_var: String,
        predicate: Box<Expr>,
    },
    Filter {
        list: Box<Expr>,
        item_var: String,
        predicate: Box<Expr>,
    },
    Map {
        list: Box<Expr>,
        item_var: String,
        body: Box<Expr>,
    },
    SumI64 {
        list: Box<Expr>,
        item_var: String,
        body: Box<Expr>,
    },
    Some(Box<Expr>),
    None {
        inner_type: Type,
    },
    Record {
        schema: SchemaId,
        fields: BTreeMap<String, Expr>,
    },
    List {
        item_type: Type,
        items: Vec<Expr>,
    },
    Concat(Vec<Expr>),
    Contains {
        haystack: Box<Expr>,
        needle: Box<Expr>,
    },
    I64ToString(Box<Expr>),
    UuidToString(Box<Expr>),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExprError {
    #[error("expression AST depth {depth} exceeds limit {limit}")]
    AstDepthExceeded { depth: usize, limit: usize },
    #[error("expression AST node count exceeds limit {limit}")]
    AstNodesExceeded { limit: usize },
    #[error("expression `{op}` requires 1..={limit} arguments, got {actual}")]
    InvalidArity {
        op: &'static str,
        limit: usize,
        actual: usize,
    },
    #[error("unknown input variable `{0}`")]
    UnknownVariable(String),
    #[error("invalid binder variable name `{0}`")]
    InvalidBinder(String),
    #[error("unknown field `{field}` on type `{target_type}`")]
    UnknownField { target_type: String, field: String },
    #[error("missing required field `{field}` when constructing `{schema}`")]
    MissingRecordField { schema: SchemaId, field: String },
    #[error("unknown field `{field}` when constructing closed record `{schema}`")]
    UnknownRecordField { schema: SchemaId, field: String },
    #[error("type mismatch in `{context}`: expected {expected}, got {actual}")]
    TypeMismatch {
        context: String,
        expected: String,
        actual: String,
    },
    #[error("mismatched branch types in `{context}`: `{left}` vs `{right}`")]
    BranchTypeMismatch {
        context: &'static str,
        left: String,
        right: String,
    },
    #[error("operator `{op:?}` does not support type `{ty}`")]
    UnsupportedOperator { op: CompareOp, ty: String },
    #[error("expression leaks sensitive field `{detail}` into a non-sensitive output")]
    SensitiveFieldLeak { detail: String },
    #[error("expression evaluation exceeded step budget {limit}")]
    StepBudgetExceeded { limit: usize },
    #[error("expression evaluation exceeded memory budget {limit} bytes")]
    MemoryBudgetExceeded { limit: usize },
    #[error("integer overflow during `{op}`")]
    IntegerOverflow { op: &'static str },
    #[error("missing runtime input `{0}`")]
    MissingRuntimeInput(String),
    #[error("unexpected runtime input `{0}`")]
    UnexpectedRuntimeInput(String),
    #[error(transparent)]
    Type(#[from] TypeError),
}

/// A compiled, typechecked Workflow v2 expression pinned to its input type environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedExpr {
    expr: Expr,
    expected_env: TypeEnv,
    output_type: Type,
    sensitive: bool,
}

impl TypedExpr {
    pub fn output_type(&self) -> &Type {
        &self.output_type
    }

    pub fn is_sensitive(&self) -> bool {
        self.sensitive
    }

    pub fn expected_env(&self) -> &TypeEnv {
        &self.expected_env
    }

    pub fn ast(&self) -> &Expr {
        &self.expr
    }
}

/// Typechecks an expression against explicit input bindings, closed schemas, and AST budgets.
pub fn compile_expr(
    expr: &Expr,
    env: &TypeEnv,
    registry: &SchemaRegistry,
    budget: &ExprBudget,
    value_budget: &ValueBudget,
    options: CompileOptions,
) -> Result<TypedExpr, ExprError> {
    for ty in env.bindings.values() {
        registry.validate_type(ty)?;
    }
    let mut checker = Checker {
        registry,
        budget,
        value_budget,
        nodes: 0,
    };
    let mut scope = env.bindings.clone();
    let mut sensitive_scope = env.sensitive_vars.clone();
    let checked = checker.check(expr, &mut scope, &mut sensitive_scope, 1)?;
    if checked.sensitive && !options.allow_sensitive_output {
        return Err(ExprError::SensitiveFieldLeak {
            detail: checked
                .sensitive_source
                .unwrap_or_else(|| "sensitive value".to_owned()),
        });
    }
    Ok(TypedExpr {
        expr: expr.clone(),
        expected_env: env.clone(),
        output_type: checked.ty,
        sensitive: checked.sensitive,
    })
}

/// Evaluates a compiled expression using ONLY explicit inputs, checking input/output
/// types, step budget, and memory budget.
pub fn evaluate_expr(
    compiled: &TypedExpr,
    inputs: &EvalEnv,
    registry: &SchemaRegistry,
    value_budget: &ValueBudget,
    expr_budget: &ExprBudget,
) -> Result<Value, ExprError> {
    for name in inputs.bindings.keys() {
        if !compiled.expected_env.bindings.contains_key(name) {
            return Err(ExprError::UnexpectedRuntimeInput(name.clone()));
        }
    }
    for (name, expected_ty) in &compiled.expected_env.bindings {
        let Some(value) = inputs.bindings.get(name) else {
            return Err(ExprError::MissingRuntimeInput(name.clone()));
        };
        validate_value(value, expected_ty, registry, value_budget)?;
    }
    let mut evaluator = Evaluator {
        expr_budget,
        value_budget,
        steps: 0,
        memory_bytes: 0,
    };
    let mut scope = inputs.bindings.clone();
    let output = evaluator.eval(&compiled.expr, &mut scope)?;
    validate_value(&output, &compiled.output_type, registry, value_budget)?;
    Ok(output)
}

struct Checked {
    ty: Type,
    sensitive: bool,
    sensitive_source: Option<String>,
}

impl Checked {
    fn plain(ty: Type) -> Self {
        Self {
            ty,
            sensitive: false,
            sensitive_source: None,
        }
    }

    fn merge_taint(&mut self, other: &Self) {
        if other.sensitive && !self.sensitive {
            self.sensitive = true;
            self.sensitive_source = other.sensitive_source.clone();
        }
    }
}

struct Checker<'a> {
    registry: &'a SchemaRegistry,
    budget: &'a ExprBudget,
    value_budget: &'a ValueBudget,
    nodes: usize,
}

impl Checker<'_> {
    fn check(
        &mut self,
        expr: &Expr,
        scope: &mut BTreeMap<String, Type>,
        sensitive_scope: &mut BTreeSet<String>,
        depth: usize,
    ) -> Result<Checked, ExprError> {
        if depth > self.budget.max_ast_depth {
            return Err(ExprError::AstDepthExceeded {
                depth,
                limit: self.budget.max_ast_depth,
            });
        }
        self.nodes += 1;
        if self.nodes > self.budget.max_ast_nodes {
            return Err(ExprError::AstNodesExceeded {
                limit: self.budget.max_ast_nodes,
            });
        }

        match expr {
            Expr::Literal { ty, value } => {
                self.registry.validate_type(ty)?;
                validate_value(value, ty, self.registry, self.value_budget)?;
                Ok(Checked::plain(ty.clone()))
            }
            Expr::Var(name) => {
                let ty = scope
                    .get(name)
                    .cloned()
                    .ok_or_else(|| ExprError::UnknownVariable(name.clone()))?;
                let sensitive = sensitive_scope.contains(name);
                Ok(Checked {
                    ty,
                    sensitive,
                    sensitive_source: sensitive.then(|| name.clone()),
                })
            }
            Expr::Field { target, field } => {
                let target_checked = self.check(target, scope, sensitive_scope, depth + 1)?;
                match &target_checked.ty {
                    Type::Record { schema } => {
                        let record_schema = self
                            .registry
                            .get(schema)
                            .ok_or_else(|| TypeError::UnknownSchema(schema.clone()))?;
                        let field_def = record_schema.fields.get(field).ok_or_else(|| {
                            ExprError::UnknownField {
                                target_type: target_checked.ty.to_string(),
                                field: field.clone(),
                            }
                        })?;
                        let sensitive = target_checked.sensitive || field_def.sensitive;
                        let sensitive_source = if field_def.sensitive {
                            Some(format!("{schema}.{field}"))
                        } else {
                            target_checked.sensitive_source
                        };
                        Ok(Checked {
                            ty: field_def.ty.clone(),
                            sensitive,
                            sensitive_source,
                        })
                    }
                    Type::EntityRef { .. } => {
                        let ty = match field.as_str() {
                            "id" => Type::Uuid,
                            "revision" => Type::option(Type::String),
                            "kind" => Type::String,
                            _ => {
                                return Err(ExprError::UnknownField {
                                    target_type: target_checked.ty.to_string(),
                                    field: field.clone(),
                                });
                            }
                        };
                        Ok(Checked {
                            ty,
                            sensitive: target_checked.sensitive,
                            sensitive_source: target_checked.sensitive_source,
                        })
                    }
                    Type::ArtifactRef => {
                        let ty = match field.as_str() {
                            "digest" | "media_type" => Type::String,
                            "size_bytes" => Type::I64,
                            _ => {
                                return Err(ExprError::UnknownField {
                                    target_type: target_checked.ty.to_string(),
                                    field: field.clone(),
                                });
                            }
                        };
                        Ok(Checked {
                            ty,
                            sensitive: target_checked.sensitive,
                            sensitive_source: target_checked.sensitive_source,
                        })
                    }
                    other => Err(ExprError::UnknownField {
                        target_type: other.to_string(),
                        field: field.clone(),
                    }),
                }
            }
            Expr::IsSome(inner) | Expr::IsNone(inner) => {
                let checked = self.check(inner, scope, sensitive_scope, depth + 1)?;
                if !matches!(checked.ty, Type::Option { .. }) {
                    return Err(ExprError::TypeMismatch {
                        context: "is_some/is_none".to_owned(),
                        expected: "Option<T>".to_owned(),
                        actual: checked.ty.to_string(),
                    });
                }
                Ok(Checked {
                    ty: Type::Bool,
                    sensitive: checked.sensitive,
                    sensitive_source: checked.sensitive_source,
                })
            }
            Expr::MatchOption {
                value,
                some_var,
                some_branch,
                none_branch,
            } => {
                validate_binder(some_var)?;
                let value_checked = self.check(value, scope, sensitive_scope, depth + 1)?;
                let Type::Option { inner } = value_checked.ty.clone() else {
                    return Err(ExprError::TypeMismatch {
                        context: "match_option".to_owned(),
                        expected: "Option<T>".to_owned(),
                        actual: value_checked.ty.to_string(),
                    });
                };
                let some_checked = self.with_binder(
                    scope,
                    sensitive_scope,
                    some_var,
                    *inner,
                    value_checked.sensitive,
                    |checker, scope, sensitive_scope| {
                        checker.check(some_branch, scope, sensitive_scope, depth + 1)
                    },
                )?;
                let none_checked = self.check(none_branch, scope, sensitive_scope, depth + 1)?;
                if some_checked.ty != none_checked.ty {
                    return Err(ExprError::BranchTypeMismatch {
                        context: "match_option",
                        left: some_checked.ty.to_string(),
                        right: none_checked.ty.to_string(),
                    });
                }
                let mut out = Checked::plain(some_checked.ty.clone());
                out.merge_taint(&value_checked);
                out.merge_taint(&some_checked);
                out.merge_taint(&none_checked);
                Ok(out)
            }
            Expr::Coalesce { value, default } => {
                let value_checked = self.check(value, scope, sensitive_scope, depth + 1)?;
                let Type::Option { inner } = value_checked.ty.clone() else {
                    return Err(ExprError::TypeMismatch {
                        context: "coalesce".to_owned(),
                        expected: "Option<T>".to_owned(),
                        actual: value_checked.ty.to_string(),
                    });
                };
                let default_checked = self.check(default, scope, sensitive_scope, depth + 1)?;
                if *inner != default_checked.ty {
                    return Err(ExprError::BranchTypeMismatch {
                        context: "coalesce",
                        left: inner.to_string(),
                        right: default_checked.ty.to_string(),
                    });
                }
                let mut out = Checked::plain(*inner);
                out.merge_taint(&value_checked);
                out.merge_taint(&default_checked);
                Ok(out)
            }
            Expr::Not(arg) => {
                let checked = self.check(arg, scope, sensitive_scope, depth + 1)?;
                expect_type(&checked.ty, &Type::Bool, "not")?;
                Ok(checked)
            }
            Expr::And(args) | Expr::Or(args) => {
                let op = if matches!(expr, Expr::And(_)) {
                    "and"
                } else {
                    "or"
                };
                if args.is_empty() || args.len() > self.budget.max_branch_args {
                    return Err(ExprError::InvalidArity {
                        op,
                        limit: self.budget.max_branch_args,
                        actual: args.len(),
                    });
                }
                let mut out = Checked::plain(Type::Bool);
                for arg in args {
                    let checked = self.check(arg, scope, sensitive_scope, depth + 1)?;
                    expect_type(&checked.ty, &Type::Bool, op)?;
                    out.merge_taint(&checked);
                }
                Ok(out)
            }
            Expr::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let cond_checked = self.check(condition, scope, sensitive_scope, depth + 1)?;
                expect_type(&cond_checked.ty, &Type::Bool, "if condition")?;
                let then_checked = self.check(then_branch, scope, sensitive_scope, depth + 1)?;
                let else_checked = self.check(else_branch, scope, sensitive_scope, depth + 1)?;
                if then_checked.ty != else_checked.ty {
                    return Err(ExprError::BranchTypeMismatch {
                        context: "if",
                        left: then_checked.ty.to_string(),
                        right: else_checked.ty.to_string(),
                    });
                }
                let mut out = Checked::plain(then_checked.ty.clone());
                out.merge_taint(&cond_checked);
                out.merge_taint(&then_checked);
                out.merge_taint(&else_checked);
                Ok(out)
            }
            Expr::Compare { op, left, right } => {
                let left_checked = self.check(left, scope, sensitive_scope, depth + 1)?;
                let right_checked = self.check(right, scope, sensitive_scope, depth + 1)?;
                if left_checked.ty != right_checked.ty {
                    return Err(ExprError::TypeMismatch {
                        context: format!("compare {op:?}"),
                        expected: left_checked.ty.to_string(),
                        actual: right_checked.ty.to_string(),
                    });
                }
                if !matches!(op, CompareOp::Eq | CompareOp::Ne)
                    && !left_checked.ty.is_ordered_scalar()
                {
                    return Err(ExprError::UnsupportedOperator {
                        op: *op,
                        ty: left_checked.ty.to_string(),
                    });
                }
                let mut out = Checked::plain(Type::Bool);
                out.merge_taint(&left_checked);
                out.merge_taint(&right_checked);
                Ok(out)
            }
            Expr::Len(list) => {
                let checked = self.check(list, scope, sensitive_scope, depth + 1)?;
                if !matches!(checked.ty, Type::List { .. }) {
                    return Err(ExprError::TypeMismatch {
                        context: "len".to_owned(),
                        expected: "List<T>".to_owned(),
                        actual: checked.ty.to_string(),
                    });
                }
                Ok(Checked {
                    ty: Type::I64,
                    sensitive: checked.sensitive,
                    sensitive_source: checked.sensitive_source,
                })
            }
            Expr::IsEmpty(list) => {
                let checked = self.check(list, scope, sensitive_scope, depth + 1)?;
                if !matches!(checked.ty, Type::List { .. }) {
                    return Err(ExprError::TypeMismatch {
                        context: "is_empty".to_owned(),
                        expected: "List<T>".to_owned(),
                        actual: checked.ty.to_string(),
                    });
                }
                Ok(Checked {
                    ty: Type::Bool,
                    sensitive: checked.sensitive,
                    sensitive_source: checked.sensitive_source,
                })
            }
            Expr::Any {
                list,
                item_var,
                predicate,
            }
            | Expr::All {
                list,
                item_var,
                predicate,
            }
            | Expr::Count {
                list,
                item_var,
                predicate,
            }
            | Expr::Filter {
                list,
                item_var,
                predicate,
            } => {
                validate_binder(item_var)?;
                let list_checked = self.check(list, scope, sensitive_scope, depth + 1)?;
                let Type::List { item } = list_checked.ty.clone() else {
                    return Err(ExprError::TypeMismatch {
                        context: "list comprehension".to_owned(),
                        expected: "List<T>".to_owned(),
                        actual: list_checked.ty.to_string(),
                    });
                };
                let pred_checked = self.with_binder(
                    scope,
                    sensitive_scope,
                    item_var,
                    *item.clone(),
                    list_checked.sensitive,
                    |checker, scope, sensitive_scope| {
                        checker.check(predicate, scope, sensitive_scope, depth + 1)
                    },
                )?;
                expect_type(&pred_checked.ty, &Type::Bool, "list predicate")?;
                let result_ty = match expr {
                    Expr::Any { .. } | Expr::All { .. } => Type::Bool,
                    Expr::Count { .. } => Type::I64,
                    Expr::Filter { .. } => Type::List { item },
                    _ => unreachable!(),
                };
                let mut out = Checked::plain(result_ty);
                out.merge_taint(&list_checked);
                out.merge_taint(&pred_checked);
                Ok(out)
            }
            Expr::Map {
                list,
                item_var,
                body,
            } => {
                validate_binder(item_var)?;
                let list_checked = self.check(list, scope, sensitive_scope, depth + 1)?;
                let Type::List { item } = list_checked.ty.clone() else {
                    return Err(ExprError::TypeMismatch {
                        context: "map".to_owned(),
                        expected: "List<T>".to_owned(),
                        actual: list_checked.ty.to_string(),
                    });
                };
                let body_checked = self.with_binder(
                    scope,
                    sensitive_scope,
                    item_var,
                    *item,
                    list_checked.sensitive,
                    |checker, scope, sensitive_scope| {
                        checker.check(body, scope, sensitive_scope, depth + 1)
                    },
                )?;
                let mut out = Checked::plain(Type::list(body_checked.ty.clone()));
                out.merge_taint(&list_checked);
                out.merge_taint(&body_checked);
                Ok(out)
            }
            Expr::SumI64 {
                list,
                item_var,
                body,
            } => {
                validate_binder(item_var)?;
                let list_checked = self.check(list, scope, sensitive_scope, depth + 1)?;
                let Type::List { item } = list_checked.ty.clone() else {
                    return Err(ExprError::TypeMismatch {
                        context: "sum_i64".to_owned(),
                        expected: "List<T>".to_owned(),
                        actual: list_checked.ty.to_string(),
                    });
                };
                let body_checked = self.with_binder(
                    scope,
                    sensitive_scope,
                    item_var,
                    *item,
                    list_checked.sensitive,
                    |checker, scope, sensitive_scope| {
                        checker.check(body, scope, sensitive_scope, depth + 1)
                    },
                )?;
                expect_type(&body_checked.ty, &Type::I64, "sum_i64 body")?;
                let mut out = Checked::plain(Type::I64);
                out.merge_taint(&list_checked);
                out.merge_taint(&body_checked);
                Ok(out)
            }
            Expr::Some(inner) => {
                let checked = self.check(inner, scope, sensitive_scope, depth + 1)?;
                Ok(Checked {
                    ty: Type::option(checked.ty),
                    sensitive: checked.sensitive,
                    sensitive_source: checked.sensitive_source,
                })
            }
            Expr::None { inner_type } => {
                self.registry.validate_type(inner_type)?;
                Ok(Checked::plain(Type::option(inner_type.clone())))
            }
            Expr::Record { schema, fields } => {
                schema.validate()?;
                let record_schema = self
                    .registry
                    .get(schema)
                    .ok_or_else(|| TypeError::UnknownSchema(schema.clone()))?;
                for field_name in fields.keys() {
                    if !record_schema.fields.contains_key(field_name) {
                        return Err(ExprError::UnknownRecordField {
                            schema: schema.clone(),
                            field: field_name.clone(),
                        });
                    }
                }
                let mut out = Checked::plain(Type::Record {
                    schema: schema.clone(),
                });
                for (field_name, field_def) in &record_schema.fields {
                    let Some(field_expr) = fields.get(field_name) else {
                        return Err(ExprError::MissingRecordField {
                            schema: schema.clone(),
                            field: field_name.clone(),
                        });
                    };
                    let checked = self.check(field_expr, scope, sensitive_scope, depth + 1)?;
                    expect_type(
                        &checked.ty,
                        &field_def.ty,
                        &format!("record {schema}.{field_name}"),
                    )?;
                    out.merge_taint(&checked);
                }
                Ok(out)
            }
            Expr::List { item_type, items } => {
                self.registry.validate_type(item_type)?;
                if items.len() > self.value_budget.max_list_len {
                    return Err(TypeError::ListLengthExceeded {
                        path: "<expr list>".to_owned(),
                        len: items.len(),
                        limit: self.value_budget.max_list_len,
                    }
                    .into());
                }
                let mut out = Checked::plain(Type::list(item_type.clone()));
                for item in items {
                    let checked = self.check(item, scope, sensitive_scope, depth + 1)?;
                    expect_type(&checked.ty, item_type, "list item")?;
                    out.merge_taint(&checked);
                }
                Ok(out)
            }
            Expr::Concat(parts) => {
                if parts.is_empty() || parts.len() > self.budget.max_branch_args {
                    return Err(ExprError::InvalidArity {
                        op: "concat",
                        limit: self.budget.max_branch_args,
                        actual: parts.len(),
                    });
                }
                let mut out = Checked::plain(Type::String);
                for part in parts {
                    let checked = self.check(part, scope, sensitive_scope, depth + 1)?;
                    expect_type(&checked.ty, &Type::String, "concat")?;
                    out.merge_taint(&checked);
                }
                Ok(out)
            }
            Expr::Contains { haystack, needle } => {
                let hay_checked = self.check(haystack, scope, sensitive_scope, depth + 1)?;
                let needle_checked = self.check(needle, scope, sensitive_scope, depth + 1)?;
                match &hay_checked.ty {
                    Type::String => expect_type(&needle_checked.ty, &Type::String, "contains")?,
                    Type::List { item } => expect_type(&needle_checked.ty, item, "contains")?,
                    other => {
                        return Err(ExprError::TypeMismatch {
                            context: "contains haystack".to_owned(),
                            expected: "String or List<T>".to_owned(),
                            actual: other.to_string(),
                        });
                    }
                }
                let mut out = Checked::plain(Type::Bool);
                out.merge_taint(&hay_checked);
                out.merge_taint(&needle_checked);
                Ok(out)
            }
            Expr::I64ToString(value) => {
                let checked = self.check(value, scope, sensitive_scope, depth + 1)?;
                expect_type(&checked.ty, &Type::I64, "i64_to_string")?;
                Ok(Checked {
                    ty: Type::String,
                    sensitive: checked.sensitive,
                    sensitive_source: checked.sensitive_source,
                })
            }
            Expr::UuidToString(value) => {
                let checked = self.check(value, scope, sensitive_scope, depth + 1)?;
                expect_type(&checked.ty, &Type::Uuid, "uuid_to_string")?;
                Ok(Checked {
                    ty: Type::String,
                    sensitive: checked.sensitive,
                    sensitive_source: checked.sensitive_source,
                })
            }
        }
    }

    fn with_binder<F>(
        &mut self,
        scope: &mut BTreeMap<String, Type>,
        sensitive_scope: &mut BTreeSet<String>,
        var: &str,
        ty: Type,
        sensitive: bool,
        f: F,
    ) -> Result<Checked, ExprError>
    where
        F: FnOnce(
            &mut Self,
            &mut BTreeMap<String, Type>,
            &mut BTreeSet<String>,
        ) -> Result<Checked, ExprError>,
    {
        let prev_ty = scope.insert(var.to_owned(), ty);
        let prev_sens = if sensitive {
            sensitive_scope.insert(var.to_owned());
            false
        } else {
            sensitive_scope.remove(var)
        };
        let result = f(self, scope, sensitive_scope);
        match prev_ty {
            Some(old) => {
                scope.insert(var.to_owned(), old);
            }
            None => {
                scope.remove(var);
            }
        }
        if prev_sens {
            sensitive_scope.insert(var.to_owned());
        } else {
            sensitive_scope.remove(var);
        }
        result
    }
}

struct Evaluator<'a> {
    expr_budget: &'a ExprBudget,
    value_budget: &'a ValueBudget,
    steps: usize,
    memory_bytes: usize,
}

impl Evaluator<'_> {
    fn step(&mut self) -> Result<(), ExprError> {
        self.steps += 1;
        if self.steps > self.expr_budget.max_steps {
            return Err(ExprError::StepBudgetExceeded {
                limit: self.expr_budget.max_steps,
            });
        }
        Ok(())
    }

    fn charge_memory(&mut self, bytes: usize) -> Result<(), ExprError> {
        self.memory_bytes = self.memory_bytes.saturating_add(bytes);
        if self.memory_bytes > self.expr_budget.max_memory_bytes {
            return Err(ExprError::MemoryBudgetExceeded {
                limit: self.expr_budget.max_memory_bytes,
            });
        }
        Ok(())
    }

    fn eval(
        &mut self,
        expr: &Expr,
        scope: &mut BTreeMap<String, Value>,
    ) -> Result<Value, ExprError> {
        self.step()?;
        match expr {
            Expr::Literal { value, .. } => {
                self.charge_memory(value.approx_memory_bytes())?;
                Ok(value.clone())
            }
            Expr::Var(name) => {
                let value = scope
                    .get(name)
                    .cloned()
                    .ok_or_else(|| ExprError::MissingRuntimeInput(name.clone()))?;
                self.charge_memory(value.approx_memory_bytes())?;
                Ok(value)
            }
            Expr::Field { target, field } => {
                let target_val = self.eval(target, scope)?;
                match target_val {
                    Value::Record(mut record) => {
                        record
                            .fields
                            .remove(field)
                            .ok_or_else(|| ExprError::UnknownField {
                                target_type: format!("Record<{}>", record.schema),
                                field: field.clone(),
                            })
                    }
                    Value::EntityRef(eref) => match field.as_str() {
                        "id" => Ok(Value::Uuid(eref.id)),
                        "revision" => Ok(match eref.revision {
                            Some(rev) => Value::some(Value::String(rev)),
                            None => Value::none(),
                        }),
                        "kind" => Ok(Value::String(eref.kind.as_str().to_owned())),
                        _ => Err(ExprError::UnknownField {
                            target_type: format!("EntityRef<{}>", eref.kind),
                            field: field.clone(),
                        }),
                    },
                    Value::ArtifactRef(aref) => match field.as_str() {
                        "digest" => Ok(Value::String(aref.digest)),
                        "media_type" => Ok(Value::String(aref.media_type)),
                        "size_bytes" => Ok(Value::I64(i64::try_from(aref.size_bytes).map_err(
                            |_| ExprError::IntegerOverflow {
                                op: "artifact_ref.size_bytes",
                            },
                        )?)),
                        _ => Err(ExprError::UnknownField {
                            target_type: "ArtifactRef".to_owned(),
                            field: field.clone(),
                        }),
                    },
                    other => Err(ExprError::UnknownField {
                        target_type: other.kind_name().to_owned(),
                        field: field.clone(),
                    }),
                }
            }
            Expr::IsSome(inner) => match self.eval(inner, scope)? {
                Value::Option(opt) => Ok(Value::Bool(opt.is_some())),
                other => Err(ExprError::TypeMismatch {
                    context: "is_some".to_owned(),
                    expected: "Option<T>".to_owned(),
                    actual: other.kind_name().to_owned(),
                }),
            },
            Expr::IsNone(inner) => match self.eval(inner, scope)? {
                Value::Option(opt) => Ok(Value::Bool(opt.is_none())),
                other => Err(ExprError::TypeMismatch {
                    context: "is_none".to_owned(),
                    expected: "Option<T>".to_owned(),
                    actual: other.kind_name().to_owned(),
                }),
            },
            Expr::MatchOption {
                value,
                some_var,
                some_branch,
                none_branch,
            } => match self.eval(value, scope)? {
                Value::Option(Some(inner)) => {
                    self.with_value_binder(scope, some_var, *inner, |eval, scope| {
                        eval.eval(some_branch, scope)
                    })
                }
                Value::Option(None) => self.eval(none_branch, scope),
                other => Err(ExprError::TypeMismatch {
                    context: "match_option".to_owned(),
                    expected: "Option<T>".to_owned(),
                    actual: other.kind_name().to_owned(),
                }),
            },
            Expr::Coalesce { value, default } => match self.eval(value, scope)? {
                Value::Option(Some(inner)) => Ok(*inner),
                Value::Option(None) => self.eval(default, scope),
                other => Err(ExprError::TypeMismatch {
                    context: "coalesce".to_owned(),
                    expected: "Option<T>".to_owned(),
                    actual: other.kind_name().to_owned(),
                }),
            },
            Expr::Not(arg) => Ok(Value::Bool(!expect_bool(self.eval(arg, scope)?, "not")?)),
            Expr::And(args) => {
                for arg in args {
                    if !expect_bool(self.eval(arg, scope)?, "and")? {
                        return Ok(Value::Bool(false));
                    }
                }
                Ok(Value::Bool(true))
            }
            Expr::Or(args) => {
                for arg in args {
                    if expect_bool(self.eval(arg, scope)?, "or")? {
                        return Ok(Value::Bool(true));
                    }
                }
                Ok(Value::Bool(false))
            }
            Expr::If {
                condition,
                then_branch,
                else_branch,
            } => {
                if expect_bool(self.eval(condition, scope)?, "if")? {
                    self.eval(then_branch, scope)
                } else {
                    self.eval(else_branch, scope)
                }
            }
            Expr::Compare { op, left, right } => {
                let l = self.eval(left, scope)?;
                let r = self.eval(right, scope)?;
                let matched = match op {
                    CompareOp::Eq => l == r,
                    CompareOp::Ne => l != r,
                    CompareOp::Lt | CompareOp::Le | CompareOp::Gt | CompareOp::Ge => {
                        let ord = compare_ordered(&l, &r, *op)?;
                        match op {
                            CompareOp::Lt => ord == Ordering::Less,
                            CompareOp::Le => ord != Ordering::Greater,
                            CompareOp::Gt => ord == Ordering::Greater,
                            CompareOp::Ge => ord != Ordering::Less,
                            _ => unreachable!(),
                        }
                    }
                };
                Ok(Value::Bool(matched))
            }
            Expr::Len(list) => match self.eval(list, scope)? {
                Value::List(items) => Ok(Value::I64(
                    i64::try_from(items.len())
                        .map_err(|_| ExprError::IntegerOverflow { op: "len" })?,
                )),
                other => Err(ExprError::TypeMismatch {
                    context: "len".to_owned(),
                    expected: "List<T>".to_owned(),
                    actual: other.kind_name().to_owned(),
                }),
            },
            Expr::IsEmpty(list) => match self.eval(list, scope)? {
                Value::List(items) => Ok(Value::Bool(items.is_empty())),
                other => Err(ExprError::TypeMismatch {
                    context: "is_empty".to_owned(),
                    expected: "List<T>".to_owned(),
                    actual: other.kind_name().to_owned(),
                }),
            },
            Expr::Any {
                list,
                item_var,
                predicate,
            } => {
                let items = expect_list(self.eval(list, scope)?, "any")?;
                for item in items {
                    self.step()?;
                    let hit = self.with_value_binder(scope, item_var, item, |eval, scope| {
                        expect_bool(eval.eval(predicate, scope)?, "any predicate")
                    })?;
                    if hit {
                        return Ok(Value::Bool(true));
                    }
                }
                Ok(Value::Bool(false))
            }
            Expr::All {
                list,
                item_var,
                predicate,
            } => {
                let items = expect_list(self.eval(list, scope)?, "all")?;
                for item in items {
                    self.step()?;
                    let hit = self.with_value_binder(scope, item_var, item, |eval, scope| {
                        expect_bool(eval.eval(predicate, scope)?, "all predicate")
                    })?;
                    if !hit {
                        return Ok(Value::Bool(false));
                    }
                }
                Ok(Value::Bool(true))
            }
            Expr::Count {
                list,
                item_var,
                predicate,
            } => {
                let items = expect_list(self.eval(list, scope)?, "count")?;
                let mut total: i64 = 0;
                for item in items {
                    self.step()?;
                    let hit = self.with_value_binder(scope, item_var, item, |eval, scope| {
                        expect_bool(eval.eval(predicate, scope)?, "count predicate")
                    })?;
                    if hit {
                        total = total
                            .checked_add(1)
                            .ok_or(ExprError::IntegerOverflow { op: "count" })?;
                    }
                }
                Ok(Value::I64(total))
            }
            Expr::Filter {
                list,
                item_var,
                predicate,
            } => {
                let items = expect_list(self.eval(list, scope)?, "filter")?;
                let mut kept = Vec::new();
                for item in items {
                    self.step()?;
                    let hit =
                        self.with_value_binder(scope, item_var, item.clone(), |eval, scope| {
                            expect_bool(eval.eval(predicate, scope)?, "filter predicate")
                        })?;
                    if hit {
                        self.charge_memory(item.approx_memory_bytes())?;
                        kept.push(item);
                    }
                }
                Ok(Value::List(kept))
            }
            Expr::Map {
                list,
                item_var,
                body,
            } => {
                let items = expect_list(self.eval(list, scope)?, "map")?;
                let mut mapped = Vec::with_capacity(items.len());
                for item in items {
                    self.step()?;
                    let out = self.with_value_binder(scope, item_var, item, |eval, scope| {
                        eval.eval(body, scope)
                    })?;
                    self.charge_memory(out.approx_memory_bytes())?;
                    mapped.push(out);
                }
                Ok(Value::List(mapped))
            }
            Expr::SumI64 {
                list,
                item_var,
                body,
            } => {
                let items = expect_list(self.eval(list, scope)?, "sum_i64")?;
                let mut acc: i64 = 0;
                for item in items {
                    self.step()?;
                    let val = self.with_value_binder(scope, item_var, item, |eval, scope| {
                        eval.eval(body, scope)
                    })?;
                    let Value::I64(n) = val else {
                        return Err(ExprError::TypeMismatch {
                            context: "sum_i64".to_owned(),
                            expected: "i64".to_owned(),
                            actual: val.kind_name().to_owned(),
                        });
                    };
                    acc = acc
                        .checked_add(n)
                        .ok_or(ExprError::IntegerOverflow { op: "sum_i64" })?;
                }
                Ok(Value::I64(acc))
            }
            Expr::Some(inner) => Ok(Value::some(self.eval(inner, scope)?)),
            Expr::None { .. } => Ok(Value::none()),
            Expr::Record { schema, fields } => {
                let mut out_fields = BTreeMap::new();
                for (name, field_expr) in fields {
                    let val = self.eval(field_expr, scope)?;
                    self.charge_memory(24 + name.len() + val.approx_memory_bytes())?;
                    out_fields.insert(name.clone(), val);
                }
                Ok(Value::Record(RecordValue {
                    schema: schema.clone(),
                    fields: out_fields,
                }))
            }
            Expr::List { items, .. } => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    let val = self.eval(item, scope)?;
                    self.charge_memory(val.approx_memory_bytes())?;
                    out.push(val);
                }
                Ok(Value::List(out))
            }
            Expr::Concat(parts) => {
                let mut result = String::new();
                for part in parts {
                    let val = self.eval(part, scope)?;
                    let Value::String(s) = val else {
                        return Err(ExprError::TypeMismatch {
                            context: "concat".to_owned(),
                            expected: "string".to_owned(),
                            actual: val.kind_name().to_owned(),
                        });
                    };
                    if result.len().saturating_add(s.len()) > self.value_budget.max_string_bytes {
                        return Err(TypeError::StringBytesExceeded {
                            path: "<concat>".to_owned(),
                            len: result.len().saturating_add(s.len()),
                            limit: self.value_budget.max_string_bytes,
                        }
                        .into());
                    }
                    self.charge_memory(s.len())?;
                    result.push_str(&s);
                }
                Ok(Value::String(result))
            }
            Expr::Contains { haystack, needle } => {
                let hay = self.eval(haystack, scope)?;
                let ndl = self.eval(needle, scope)?;
                match (hay, ndl) {
                    (Value::String(h), Value::String(n)) => Ok(Value::Bool(h.contains(&n))),
                    (Value::List(items), target) => {
                        for item in &items {
                            self.step()?;
                            if *item == target {
                                return Ok(Value::Bool(true));
                            }
                        }
                        Ok(Value::Bool(false))
                    }
                    (h, _) => Err(ExprError::TypeMismatch {
                        context: "contains".to_owned(),
                        expected: "String or List<T>".to_owned(),
                        actual: h.kind_name().to_owned(),
                    }),
                }
            }
            Expr::I64ToString(value) => match self.eval(value, scope)? {
                Value::I64(n) => {
                    let s = n.to_string();
                    self.charge_memory(24 + s.len())?;
                    Ok(Value::String(s))
                }
                other => Err(ExprError::TypeMismatch {
                    context: "i64_to_string".to_owned(),
                    expected: "i64".to_owned(),
                    actual: other.kind_name().to_owned(),
                }),
            },
            Expr::UuidToString(value) => match self.eval(value, scope)? {
                Value::Uuid(u) => {
                    let s = u.hyphenated().to_string();
                    self.charge_memory(24 + s.len())?;
                    Ok(Value::String(s))
                }
                other => Err(ExprError::TypeMismatch {
                    context: "uuid_to_string".to_owned(),
                    expected: "uuid".to_owned(),
                    actual: other.kind_name().to_owned(),
                }),
            },
        }
    }

    fn with_value_binder<T, F>(
        &mut self,
        scope: &mut BTreeMap<String, Value>,
        var: &str,
        value: Value,
        f: F,
    ) -> Result<T, ExprError>
    where
        F: FnOnce(&mut Self, &mut BTreeMap<String, Value>) -> Result<T, ExprError>,
    {
        let prev = scope.insert(var.to_owned(), value);
        let result = f(self, scope);
        match prev {
            Some(old) => {
                scope.insert(var.to_owned(), old);
            }
            None => {
                scope.remove(var);
            }
        }
        result
    }
}

fn validate_binder(name: &str) -> Result<(), ExprError> {
    let mut bytes = name.bytes();
    let valid = !name.is_empty()
        && name.len() <= 64
        && bytes.next().is_some_and(|b| b.is_ascii_lowercase())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if !valid {
        return Err(ExprError::InvalidBinder(name.to_owned()));
    }
    Ok(())
}

fn expect_type(actual: &Type, expected: &Type, context: &str) -> Result<(), ExprError> {
    if actual != expected {
        return Err(ExprError::TypeMismatch {
            context: context.to_owned(),
            expected: expected.to_string(),
            actual: actual.to_string(),
        });
    }
    Ok(())
}

fn expect_bool(value: Value, context: &str) -> Result<bool, ExprError> {
    match value {
        Value::Bool(b) => Ok(b),
        other => Err(ExprError::TypeMismatch {
            context: context.to_owned(),
            expected: "bool".to_owned(),
            actual: other.kind_name().to_owned(),
        }),
    }
}

fn expect_list(value: Value, context: &str) -> Result<Vec<Value>, ExprError> {
    match value {
        Value::List(items) => Ok(items),
        other => Err(ExprError::TypeMismatch {
            context: context.to_owned(),
            expected: "List<T>".to_owned(),
            actual: other.kind_name().to_owned(),
        }),
    }
}

fn compare_ordered(left: &Value, right: &Value, op: CompareOp) -> Result<Ordering, ExprError> {
    match (left, right) {
        (Value::I64(a), Value::I64(b)) => Ok(a.cmp(b)),
        (Value::String(a), Value::String(b)) => Ok(a.cmp(b)),
        (Value::Date(a), Value::Date(b)) => Ok(a.cmp(b)),
        (Value::Instant(a), Value::Instant(b)) => Ok(a.cmp(b)),
        (Value::Duration(a), Value::Duration(b)) => Ok(a.cmp(b)),
        (a, _) => Err(ExprError::UnsupportedOperator {
            op,
            ty: a.kind_name().to_owned(),
        }),
    }
}
