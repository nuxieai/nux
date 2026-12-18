//! The loader's checks of the `rules` table, and what the `Valid` and
//! `Problem` instructions it checks with the bodies need to know of it.
//! Each rule names a field that exists and fits its type, read as
//! [`Reading::of`] reads it for [`crate::rules`]; a number is finite, and
//! for a text or a list a whole number of at least 1; a field has at most
//! one rule of each kind, and its `Least` is not above its `Most`. Each
//! loop charges the loader's one work meter.

use crate::ids::{FieldId, RowId, TypeId};
use crate::load::{Malformed, Meter, Problem, Table, malformed};
use crate::rules::{Holds, Read, Reading};
use crate::tables::{RuleKind, Tables};

/// The rules of one field seen so far.
#[derive(Clone, Copy, Default)]
struct Seen {
    required: bool,
    format: bool,
    least: Option<f64>,
    most: Option<f64>,
}

pub(crate) fn check_rule_rows(t: &Tables, meter: &mut Meter) -> Result<(), Malformed> {
    meter.charge(t.fields.len(), Table::Rules, 0)?;
    let mut seen = vec![Seen::default(); t.fields.len()];
    for (row, rule) in t.rules.iter().enumerate() {
        meter.charge(1, Table::Rules, row)?;
        let (Some(field), Some(had)) = (t.fields.get(rule.field.index()), seen.get_mut(rule.field.index())) else {
            return Err(malformed(Table::Rules, row, "field", Problem::OutOfRange));
        };
        let Some(reading) = Reading::of(t, field.ty) else {
            return Err(malformed(Table::Rules, row, "field", Problem::OutOfRange));
        };
        if !reading.fits(rule.kind) {
            return Err(malformed(Table::Rules, row, "kind", Problem::RuleMisfit));
        }
        if let RuleKind::Least(n) | RuleKind::Most(n) = rule.kind {
            if !n.is_finite() {
                return Err(malformed(Table::Rules, row, "number", Problem::NotFinite));
            }
            if matches!(reading.of, Read::Text | Read::List) && (n.fract() != 0.0 || n < 1.0) {
                return Err(malformed(Table::Rules, row, "number", Problem::NotACount));
            }
        }
        let twice = match rule.kind {
            RuleKind::Required => core::mem::replace(&mut had.required, true),
            RuleKind::Format(_) => core::mem::replace(&mut had.format, true),
            RuleKind::Least(n) => had.least.replace(n).is_some(),
            RuleKind::Most(n) => had.most.replace(n).is_some(),
        };
        if twice {
            return Err(malformed(Table::Rules, row, "kind", Problem::RuleTwice));
        }
        if let (Some(least), Some(most)) = (had.least, had.most) {
            if least > most {
                return Err(malformed(Table::Rules, row, "number", Problem::LeastAboveMost));
            }
        }
    }
    Ok(())
}

/// What a `Valid` or a `Problem` may name: per field, whether it has a
/// rule; per type, whether it is a shape that has a rule on a field it
/// reads inward, through fields whose type is a shape, an optional shape or
/// a list of shapes ([`Holds`]). Worked out once for the plan, before its
/// bodies are checked.
pub(crate) struct Judged {
    fields: Vec<bool>,
    shapes: Vec<bool>,
}

impl Judged {
    pub(crate) fn new(t: &Tables, meter: &mut Meter) -> Result<Judged, Malformed> {
        meter.charge(
            t.rules.len().saturating_add(t.fields.len().saturating_mul(2)).saturating_add(t.types.len()),
            Table::Rules,
            0,
        )?;
        let mut fields = vec![false; t.fields.len()];
        for rule in &t.rules {
            if let Some(ruled) = fields.get_mut(rule.field.index()) {
                *ruled = true;
            }
        }
        // Each shape's holders: the shapes with a field that holds it.
        let mut holders: Vec<Vec<TypeId>> = vec![Vec::new(); t.types.len()];
        let mut shapes = vec![false; t.types.len()];
        let mut pending: Vec<TypeId> = Vec::new();
        for (row, field) in t.fields.iter().enumerate() {
            if fields.get(row).copied().unwrap_or(false) {
                if let Some(mark) = shapes.get_mut(field.shape.index()) {
                    if !*mark {
                        *mark = true;
                        pending.push(field.shape);
                    }
                }
            }
            if let Some(holds) = Holds::of(t, field.ty) {
                if let Some(list) = holders.get_mut(holds.shape().index()) {
                    list.push(field.shape);
                }
            }
        }
        // Each holder is pushed at most once, so this is linear in the
        // fields.
        while let Some(shape) = pending.pop() {
            for holder in holders.get(shape.index()).map_or(&[][..], Vec::as_slice) {
                if let Some(mark) = shapes.get_mut(holder.index()) {
                    if !*mark {
                        *mark = true;
                        pending.push(*holder);
                    }
                }
            }
        }
        Ok(Judged { fields, shapes })
    }

    /// Whether the field has a rule.
    pub(crate) fn field(&self, field: FieldId) -> bool {
        self.fields.get(field.index()).copied().unwrap_or(false)
    }

    /// Whether the shape has a rule on a field it reads inward.
    pub(crate) fn shape(&self, shape: TypeId) -> bool {
        self.shapes.get(shape.index()).copied().unwrap_or(false)
    }
}
