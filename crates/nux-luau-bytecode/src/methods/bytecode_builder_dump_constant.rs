use crate::enums::r#type::Type;
use crate::functions::ceillog_2::ceillog_2;
use crate::functions::printable_string_constant::printableStringConstant;
use crate::methods::bytecode_builder_get_string_hash::bytecode_builder_get_string_hash;
use crate::records::bytecode_builder::BytecodeBuilder;
use alloc::string::String;
use nux_luau_common::functions::format_append::formatAppend;
use nux_luau_common::functions::format_g::format_g;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;

fn format_escaped_bytes(result: &mut String, bytes: &[u8]) {
    for &b in bytes {
        if !(b' '..0x7f).contains(&b) {
            formatAppend(result, format_args!("\\x{:02X}", b));
        } else {
            formatAppend(result, format_args!("{}", b as char));
        }
    }
}

fn format_utf8_or_escaped(result: &mut String, bytes: &[u8]) {
    if let Ok(text) = core::str::from_utf8(bytes) {
        formatAppend(result, format_args!("{}", text));
    } else {
        format_escaped_bytes(result, bytes);
    }
}

impl BytecodeBuilder<'_> {
    pub fn dump_constant(&self, result: &mut String, k: i32, detailed: bool) {
        let Some(data) = usize::try_from(k)
            .ok()
            .and_then(|idx| self.constants.get(idx))
        else {
            LUAU_ASSERT!(false);
            return;
        };

        match data.r#type {
            Type::Type_Nil => formatAppend(result, format_args!("nil")),
            Type::Type_Boolean => formatAppend(
                result,
                format_args!(
                    "{}",
                    if data.value.as_bool() {
                        "true"
                    } else {
                        "false"
                    }
                ),
            ),
            Type::Type_Number => formatAppend(
                result,
                format_args!("{}", format_g(data.value.as_number(), 17)),
            ),
            Type::Type_Integer => {
                formatAppend(result, format_args!("{}", data.value.as_integer64()))
            }
            Type::Type_Vectorf => {
                let [v0, v1, v2, v3] = data.value.as_vectorf();
                if v3 == 0.0 {
                    formatAppend(
                        result,
                        format_args!(
                            "{}, {}, {}",
                            format_g(v0 as f64, 9),
                            format_g(v1 as f64, 9),
                            format_g(v2 as f64, 9)
                        ),
                    );
                } else {
                    formatAppend(
                        result,
                        format_args!(
                            "{}, {}, {}, {}",
                            format_g(v0 as f64, 9),
                            format_g(v1 as f64, 9),
                            format_g(v2 as f64, 9),
                            format_g(v3 as f64, 9)
                        ),
                    );
                }
            }
            Type::Type_Vectord => {
                let [v0, v1, v2, v3] = data.value.as_vectord();
                if nux_luau_common::FFlag::LuauCompileEmitVectorDouble.get() {
                    if v3 == 0.0 {
                        formatAppend(
                            result,
                            format_args!(
                                "{}, {}, {}",
                                format_g(v0, 17),
                                format_g(v1, 17),
                                format_g(v2, 17)
                            ),
                        );
                    } else {
                        formatAppend(
                            result,
                            format_args!(
                                "{}, {}, {}, {}",
                                format_g(v0, 17),
                                format_g(v1, 17),
                                format_g(v2, 17),
                                format_g(v3, 17)
                            ),
                        );
                    }
                } else if v3 as f32 == 0.0 {
                    formatAppend(
                        result,
                        format_args!(
                            "{}, {}, {}",
                            format_g(v0 as f32 as f64, 9),
                            format_g(v1 as f32 as f64, 9),
                            format_g(v2 as f32 as f64, 9)
                        ),
                    );
                } else {
                    formatAppend(
                        result,
                        format_args!(
                            "{}, {}, {}, {}",
                            format_g(v0 as f32 as f64, 9),
                            format_g(v1 as f32 as f64, 9),
                            format_g(v2 as f32 as f64, 9),
                            format_g(v3 as f32 as f64, 9)
                        ),
                    );
                }
            }
            Type::Type_String => {
                let str_idx = data.value.as_string();
                let Some(s) = (str_idx as usize)
                    .checked_sub(1)
                    .and_then(|idx| self.debug_strings.get(idx))
                else {
                    return;
                };
                let bytes = s.as_bytes();
                if printableStringConstant(bytes) {
                    if let Ok(text) = core::str::from_utf8(bytes) {
                        if s.len() < 32 {
                            formatAppend(result, format_args!("'{:.*}'", s.len(), text));
                        } else {
                            formatAppend(result, format_args!("'{:.*}'...", 32, text));
                        }
                    } else {
                        formatAppend(result, format_args!("'"));
                        format_escaped_bytes(result, bytes.get(..32).unwrap_or(bytes));
                        if s.len() >= 32 {
                            formatAppend(result, format_args!("'..."));
                        } else {
                            formatAppend(result, format_args!("'"));
                        }
                    }
                } else {
                    formatAppend(result, format_args!("'"));
                    format_escaped_bytes(result, bytes.get(..32).unwrap_or(bytes));
                    if s.len() >= 32 {
                        formatAppend(result, format_args!("'..."));
                    } else {
                        formatAppend(result, format_args!("'"));
                    }
                }
            }
            Type::Type_Import => {
                let mut id0: i32 = -1;
                let mut id1: i32 = -1;
                let mut id2: i32 = -1;
                let count = BytecodeBuilder::decompose_import_id(
                    data.value.as_import(),
                    &mut id0,
                    &mut id1,
                    &mut id2,
                );
                let ids = [id0, id1, id2];
                for (part_idx, &id_val) in ids
                    .iter()
                    .take(usize::try_from(count).unwrap_or(0))
                    .enumerate()
                {
                    let Some(&id) = usize::try_from(id_val)
                        .ok()
                        .and_then(|i| self.constants.get(i))
                    else {
                        break;
                    };
                    let id_str = id.value.as_string();
                    LUAU_ASSERT!(
                        id.r#type == Type::Type_String
                            && id_str as usize <= self.debug_strings.len()
                    );
                    let Some(s) = (id_str as usize)
                        .checked_sub(1)
                        .and_then(|i| self.debug_strings.get(i))
                    else {
                        break;
                    };
                    if part_idx > 0 {
                        formatAppend(result, format_args!("."));
                    }
                    format_utf8_or_escaped(result, s.as_bytes());
                }
            }
            Type::Type_Table => {
                if detailed {
                    let Some(shape) = self.table_shapes.get(data.value.as_table() as usize) else {
                        return;
                    };
                    let sizenode = if shape.length > 0 {
                        1u32.checked_shl(ceillog_2(shape.length as i32) as u32)
                            .unwrap_or(0)
                    } else {
                        0u32
                    };
                    let mask = sizenode.saturating_sub(1);

                    let shape_len = (shape.length as usize).min(shape.keys.len());
                    let mut slots = vec![0u32; shape_len];
                    let mut slot_owner = vec![!0u32; sizenode as usize];

                    for (i, slot_entry) in slots.iter_mut().enumerate() {
                        let Some(&key_id) = shape.keys.get(i) else {
                            break;
                        };
                        let Some(key_const) = usize::try_from(key_id)
                            .ok()
                            .and_then(|idx| self.constants.get(idx))
                        else {
                            continue;
                        };
                        let key_str = key_const.value.as_string();
                        LUAU_ASSERT!(key_const.r#type == Type::Type_String && key_str != 0);
                        let Some(s) = (key_str as usize)
                            .checked_sub(1)
                            .and_then(|idx| self.debug_strings.get(idx))
                        else {
                            continue;
                        };
                        let hash = bytecode_builder_get_string_hash(s);
                        let slot = hash & mask;
                        *slot_entry = slot;

                        if let Some(owner) = slot_owner.get_mut(slot as usize) {
                            if *owner == !0u32 {
                                *owner = i as u32;
                            }
                        }
                    }

                    formatAppend(result, format_args!("{{"));

                    for (i, &slot) in slots.iter().enumerate() {
                        if i > 0 {
                            formatAppend(result, format_args!(", "));
                        }

                        formatAppend(result, format_args!("["));
                        if let Some(&key_id) = shape.keys.get(i) {
                            self.dump_constant(result, key_id, false);
                        }
                        formatAppend(result, format_args!("]"));

                        if shape.hasConstants {
                            if let Some(&const_id) = shape.constants.get(i) {
                                if const_id != -1 {
                                    formatAppend(result, format_args!(" = "));
                                    self.dump_constant(result, const_id, false);
                                }
                            }
                        }

                        formatAppend(result, format_args!(" #{}", slot));

                        if slot_owner.get(slot as usize).copied() != Some(i as u32) {
                            formatAppend(result, format_args!(" (conflict)"));
                        }
                    }

                    formatAppend(result, format_args!("}} sizenode={}", sizenode));
                } else {
                    formatAppend(result, format_args!("{{...}}"));
                }
            }
            Type::Type_Closure => {
                let Some(func) = self.functions.get(data.value.as_closure() as usize) else {
                    return;
                };
                if detailed {
                    if !func.dumpname.is_empty() {
                        formatAppend(result, format_args!("function {}", func.dumpname));
                    } else {
                        formatAppend(result, format_args!("function"));
                    }
                } else if !func.dumpname.is_empty() {
                    formatAppend(result, format_args!("'{}'", func.dumpname));
                }
            }
            Type::Type_ClassShape => {
                let Some(cs) = self.class_shapes.get(data.value.as_class_shape() as usize) else {
                    return;
                };
                let Some(class_name_const) = usize::try_from(cs.className)
                    .ok()
                    .and_then(|idx| self.constants.get(idx))
                else {
                    return;
                };
                let class_name_str = class_name_const.value.as_string();
                LUAU_ASSERT!(
                    class_name_const.r#type == Type::Type_String
                        && class_name_str as usize <= self.debug_strings.len()
                );
                let Some(s) = (class_name_str as usize)
                    .checked_sub(1)
                    .and_then(|idx| self.debug_strings.get(idx))
                else {
                    return;
                };
                let bytes = s.as_bytes();
                LUAU_ASSERT!(printableStringConstant(bytes));
                formatAppend(result, format_args!("class "));
                format_utf8_or_escaped(result, bytes);
                formatAppend(
                    result,
                    format_args!(
                        " (props: {}, methods: {})",
                        cs.propertyNames.len(),
                        cs.methodNames.len()
                    ),
                );
            }
        }
    }
}
