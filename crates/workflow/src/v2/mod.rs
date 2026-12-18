//! Workflow Engine v2 explicit type system, canonical codec, restricted expressions,
//! and versioned typed Action contracts.
//!
//! This module is additive and leaves all v1 parsing, compilation, publication,
//! approval, and effect contracts untouched.

pub mod action;
pub mod codec;
pub mod expr;
pub mod types;

pub use action::{
    V2ActionBinding, V2ActionCapability, V2ActionDescriptor, V2ActionEffect, V2ActionError,
    V2ActionExecutionClass, V2ActionIdempotency, V2ActionOutput, V2ActionRegistry,
    WORK_QUERY_V1_ID, WORK_QUERY_V1_IMPLEMENTATION, WORK_QUERY_V1_MAX_ITEMS,
    WORK_QUERY_V1_MAX_PAGE_BYTES, WORK_QUERY_V1_VERSION,
};
pub use codec::{
    CodecError, V2_CODEC_VERSION, canonical_digest, decode_canonical, encode_canonical,
};
pub use expr::{
    CompareOp, CompileOptions, EvalEnv, Expr, ExprBudget, ExprError, TypeEnv, TypedExpr,
    V2_EXPR_SEMANTICS_VERSION, compile_expr, evaluate_expr,
};
pub use types::{
    ArtifactRef, DurationValue, EntityKind, EntityRef, MAX_ARTIFACT_BYTES, MAX_DURATION_MS,
    MAX_FIELD_NAME_BYTES, MAX_MEDIA_TYPE_BYTES, MAX_SCHEMA_NAME_BYTES, MAX_YEAR, MIN_YEAR,
    RecordField, RecordSchema, RecordValue, SchemaId, SchemaRegistry, Type, TypeError,
    V2_TYPE_SYSTEM_VERSION, Value, ValueBudget, is_valid_sha256_hex, validate_value,
};
