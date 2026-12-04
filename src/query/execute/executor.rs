use crate::error::{Error, Result};
use crate::query::execute::context::ExecutionContext;
use crate::query::execute::operators::{
    run_distinct, run_filter, run_hash_aggregate, run_limit, run_nested_loop_join, run_offset,
    run_project, run_seq_scan, run_sort,
};
use crate::query::execute::tuple::{Tuple, TupleSchema};
use crate::query::physical::{PhysicalField, PhysicalPlan};

#[derive(Debug, Clone, PartialEq)]
pub struct ExecuteOutput {
    pub columns: Vec<PhysicalField>,
    pub schema: TupleSchema,
    pub tuples: Vec<Tuple>,
}

pub fn execute(plan: &PhysicalPlan, ctx: &ExecutionContext<'_>) -> Result<ExecuteOutput> {
    let columns = plan.schema().to_vec();
    let (schema, tuples) = execute_inner(plan, ctx)?;
    if columns.len() != schema.arity() {
        return Err(Error::execute(format!(
            "physical output arity {} does not match executed tuple arity {}",
            columns.len(),
            schema.arity()
        )));
    }
    Ok(ExecuteOutput {
        columns,
        schema,
        tuples,
    })
}

fn execute_inner(
    plan: &PhysicalPlan,
    ctx: &ExecutionContext<'_>,
) -> Result<(TupleSchema, Vec<Tuple>)> {
    match plan {
        PhysicalPlan::SeqScan { table_id, .. } => run_seq_scan(ctx, *table_id),
        PhysicalPlan::Filter {
            input, predicate, ..
        } => {
            let (schema, tuples) = execute_inner(input, ctx)?;
            run_filter(&schema, tuples, predicate)
        }
        PhysicalPlan::Project { input, items, .. } => {
            let (schema, tuples) = execute_inner(input, ctx)?;
            run_project(&schema, tuples, items)
        }
        PhysicalPlan::Sort { input, keys, .. } => {
            let (schema, tuples) = execute_inner(input, ctx)?;
            run_sort(schema, tuples, keys)
        }
        PhysicalPlan::Distinct { input, .. } => {
            let (schema, tuples) = execute_inner(input, ctx)?;
            run_distinct(schema, tuples)
        }
        PhysicalPlan::HashAggregate {
            input,
            group_by,
            aggregates,
            ..
        } => {
            let (schema, tuples) = execute_inner(input, ctx)?;
            run_hash_aggregate(&schema, tuples, group_by, aggregates)
        }
        PhysicalPlan::NestedLoopJoin {
            join_type,
            left,
            right,
            on,
            ..
        } => {
            let (left_schema, left_tuples) = execute_inner(left, ctx)?;
            let (right_schema, right_tuples) = execute_inner(right, ctx)?;
            run_nested_loop_join(
                *join_type,
                &left_schema,
                left_tuples,
                &right_schema,
                right_tuples,
                on.as_ref(),
            )
        }
        PhysicalPlan::Offset { input, count, .. } => {
            let (schema, tuples) = execute_inner(input, ctx)?;
            run_offset(schema, tuples, *count)
        }
        PhysicalPlan::Limit { input, count, .. } => {
            let (schema, tuples) = execute_inner(input, ctx)?;
            run_limit(schema, tuples, *count)
        }
    }
}
