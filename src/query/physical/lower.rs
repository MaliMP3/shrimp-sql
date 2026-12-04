use crate::error::Result;
use crate::query::ast::JoinType;
use crate::query::physical::error::physical_err;
use crate::query::physical::plan::{PhysicalField, PhysicalPlan};
use crate::query::planner::{LogicalField, LogicalPlan};
use crate::query::semantic::AnalyzedExpr;

pub fn lower(plan: &LogicalPlan) -> Result<PhysicalPlan> {
    match plan {
        LogicalPlan::Scan {
            table_id,
            table_name,
            alias,
            schema,
        } => Ok(PhysicalPlan::SeqScan {
            table_id: *table_id,
            table_name: table_name.clone(),
            alias: alias.clone(),
            schema: map_schema(schema),
        }),
        LogicalPlan::Join {
            join_type,
            left,
            right,
            on,
            schema,
        } => {
            validate_join(*join_type, on.as_ref())?;
            Ok(PhysicalPlan::NestedLoopJoin {
                join_type: *join_type,
                left: Box::new(lower(left)?),
                right: Box::new(lower(right)?),
                on: on.clone(),
                schema: map_schema(schema),
            })
        }
        LogicalPlan::Filter {
            input,
            predicate,
            schema,
        } => {
            let input = lower(input)?;
            ensure_passthrough_schema("Filter", input.schema(), schema)?;
            Ok(PhysicalPlan::Filter {
                input: Box::new(input),
                predicate: predicate.clone(),
                schema: map_schema(schema),
            })
        }
        LogicalPlan::Project {
            input,
            items,
            schema,
        } => {
            if items.len() != schema.len() {
                return Err(physical_err(format!(
                    "Project items ({}) and schema ({}) length mismatch",
                    items.len(),
                    schema.len()
                )));
            }
            Ok(PhysicalPlan::Project {
                input: Box::new(lower(input)?),
                items: items.clone(),
                schema: map_schema(schema),
            })
        }
        LogicalPlan::Aggregate {
            input,
            group_by,
            aggregates,
            schema,
        } => {
            let expected = group_by.len() + aggregates.len();
            if schema.len() != expected {
                return Err(physical_err(format!(
                    "Aggregate schema length {} does not match group_by ({}) + aggregates ({})",
                    schema.len(),
                    group_by.len(),
                    aggregates.len()
                )));
            }
            Ok(PhysicalPlan::HashAggregate {
                input: Box::new(lower(input)?),
                group_by: group_by.clone(),
                aggregates: aggregates.clone(),
                schema: map_schema(schema),
            })
        }
        LogicalPlan::Distinct { input, schema } => {
            let input = lower(input)?;
            ensure_passthrough_schema("Distinct", input.schema(), schema)?;
            Ok(PhysicalPlan::Distinct {
                input: Box::new(input),
                schema: map_schema(schema),
            })
        }
        LogicalPlan::Sort {
            input,
            keys,
            schema,
        } => {
            if keys.is_empty() {
                return Err(physical_err("Sort requires at least one key"));
            }
            let input = lower(input)?;
            ensure_passthrough_schema("Sort", input.schema(), schema)?;
            Ok(PhysicalPlan::Sort {
                input: Box::new(input),
                keys: keys.clone(),
                schema: map_schema(schema),
            })
        }
        LogicalPlan::Offset {
            input,
            count,
            schema,
        } => {
            if *count < 0 {
                return Err(physical_err(format!(
                    "OFFSET must be non-negative, got {count}"
                )));
            }
            let input = lower(input)?;
            ensure_passthrough_schema("Offset", input.schema(), schema)?;
            Ok(PhysicalPlan::Offset {
                input: Box::new(input),
                count: *count,
                schema: map_schema(schema),
            })
        }
        LogicalPlan::Limit {
            input,
            count,
            schema,
        } => {
            if *count < 0 {
                return Err(physical_err(format!(
                    "LIMIT must be non-negative, got {count}"
                )));
            }
            let input = lower(input)?;
            ensure_passthrough_schema("Limit", input.schema(), schema)?;
            Ok(PhysicalPlan::Limit {
                input: Box::new(input),
                count: *count,
                schema: map_schema(schema),
            })
        }
    }
}

fn map_schema(fields: &[LogicalField]) -> Vec<PhysicalField> {
    fields
        .iter()
        .map(|f| PhysicalField {
            name: f.name.clone(),
            data_type: f.data_type,
        })
        .collect()
}

fn validate_join(join_type: JoinType, on: Option<&AnalyzedExpr>) -> Result<()> {
    match (join_type, on) {
        (JoinType::Cross, Some(_)) => Err(physical_err(
            "CROSS JOIN must not have ON when lowering to NestedLoopJoin",
        )),
        (JoinType::Cross, None) => Ok(()),
        (_, None) => Err(physical_err(
            "non-CROSS JOIN requires ON when lowering to NestedLoopJoin",
        )),
        (_, Some(_)) => Ok(()),
    }
}

fn ensure_passthrough_schema(
    op: &str,
    input_schema: &[PhysicalField],
    output_schema: &[LogicalField],
) -> Result<()> {
    if input_schema.len() != output_schema.len() {
        return Err(physical_err(format!(
            "{op} schema length {} does not match input schema length {}",
            output_schema.len(),
            input_schema.len()
        )));
    }
    for (i, (inp, out)) in input_schema.iter().zip(output_schema.iter()).enumerate() {
        if inp.name != out.name || inp.data_type != out.data_type {
            return Err(physical_err(format!(
                "{op} schema field {i} mismatch: input {:?} vs output {:?}",
                (inp.name.as_str(), inp.data_type),
                (out.name.as_str(), out.data_type)
            )));
        }
    }
    Ok(())
}
