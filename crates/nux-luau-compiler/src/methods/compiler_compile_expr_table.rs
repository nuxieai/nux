use crate::enums::type_constant_folding::Type;
use crate::functions::sref_compiler_alt_c::with_ast_array_bytes;
use crate::records::compiler::Compiler;
use nux_luau_ast::records::ast_expr_constant_string::AstExprConstantString;
use nux_luau_ast::records::ast_expr_table::{AstExprTable, ItemKind};
use nux_luau_ast::records::ast_expr_varargs::AstExprVarargs;
use nux_luau_ast::rtti;
use nux_luau_common::enums::luau_opcode::LuauOpcode;
use nux_luau_common::macros::luau_assert::LUAU_ASSERT;
use nux_luau_common::records::insertion_ordered_map::InsertionOrderedMap;

impl<'a, 'enc> Compiler<'a, 'enc> {
    pub fn compile_expr_table(
        &mut self,
        expr: *mut AstExprTable,
        target: u8,
        target_temp: bool,
    ) -> Result<(), crate::records::compiler::CompileAbort> {
        let expr_ref = unsafe { &*expr };
        let items = expr_ref.items.as_slice();
        if items.is_empty() {
            let shape = self.table_shapes.find(&expr).copied().unwrap_or_default();
            self.bytecode
                .add_debug_remark(format_args!("allocation: table hash {}", shape.hash_size));
            self.bytecode.emit_abc(
                LuauOpcode::LOP_NEWTABLE,
                target,
                Self::encode_hash_size(shape.hash_size),
                0,
            );
            self.bytecode.emit_aux(shape.array_size);
            return Ok(());
        }

        let mut array_size: u32 = 0;
        let mut hash_size: u32 = 0;
        let mut record_size: u32 = 0;
        for item in items {
            array_size = array_size.saturating_add(u32::from(item.kind == ItemKind::List));
            hash_size = hash_size.saturating_add(u32::from(item.kind != ItemKind::List));
            record_size = record_size.saturating_add(u32::from(item.kind == ItemKind::Record));
        }

        let mut index_size: u32 = 0;
        if array_size == 0 && hash_size > 0 {
            for item in items {
                LUAU_ASSERT!(!item.key.is_null());
                if let Some(ckey) = self.constants.find(&item.key) {
                    if ckey.r#type == Type::Type_Number {
                        let val = ckey.data.as_number();
                        if val == f64::from(index_size.saturating_add(1)) {
                            index_size = index_size.saturating_add(1);
                        }
                    }
                }
            }
            if hash_size == record_size.saturating_add(index_size) {
                hash_size = record_size;
            } else {
                index_size = 0;
            }
        }

        let encoded_hash_size = Self::encode_hash_size(hash_size);
        let saved_reg_top = self.reg_top;
        // Optimization: if target is a temp register, compute the result directly into it.
        let reg = if target_temp {
            target
        } else {
            self.alloc_reg(expr as *mut _, 1)?
        };

        type BcTableShape = nux_luau_bytecode::records::table_shape::TableShape;

        // flattening map for record fields (template-table path).
        let mut last_key_val: InsertionOrderedMap<i32, i32> = InsertionOrderedMap::new();

        // Optimization: when all items are record fields, use template tables (DUPTABLE).
        if array_size == 0
            && index_size == 0
            && hash_size == record_size
            && (1..=BcTableShape::kMaxLength).contains(&record_size)
        {
            let mut shape = BcTableShape::default();

            for item in items {
                LUAU_ASSERT!(item.kind == ItemKind::Record);
                let (key_cid, key_loc) = unsafe {
                    let ckey = rtti::ast_node_as::<AstExprConstantString>(item.key as *mut _);
                    LUAU_ASSERT!(!ckey.is_null());
                    let ckey_ref = &*ckey;
                    let key_cid = with_ast_array_bytes(ckey_ref.value, |bytes| {
                        self.bytecode.add_constant_string_bytes(bytes)
                    });
                    (key_cid, ckey_ref.base.base.location)
                };
                if key_cid < 0 {
                    return Err(self.abort_compile(
                        key_loc,
                        format_args!("Exceeded constant limit; simplify the code to compile"),
                    ));
                }
                let value_cid = self.get_constant_index(item.value)?;
                if let Some(&existing) = last_key_val.get(&key_cid) {
                    if existing == -1 {
                        continue;
                    }
                }
                if let Some(slot) = last_key_val.get_or_default(key_cid) {
                    *slot = value_cid;
                }
            }

            for &(key_cid, value_cid) in last_key_val.iter() {
                LUAU_ASSERT!(shape.length < BcTableShape::kMaxLength);
                let idx = shape.length as usize;
                if let (Some(k_slot), Some(c_slot)) =
                    (shape.keys.get_mut(idx), shape.constants.get_mut(idx))
                {
                    *k_slot = key_cid;
                    *c_slot = value_cid;
                }
                if value_cid >= 0 {
                    shape.hasConstants = true;
                }
                shape.length = shape.length.saturating_add(1);
            }

            let tid = self.bytecode.add_constant_table(&shape);
            if tid < 0 {
                return Err(self.abort_compile(
                    expr_ref.base.base.location,
                    format_args!("Exceeded constant limit; simplify the code to compile"),
                ));
            }
            self.bytecode
                .add_debug_remark(format_args!("allocation: table template {}", hash_size));

            if tid < 32768 {
                self.bytecode
                    .emit_ad(LuauOpcode::LOP_DUPTABLE, reg, tid as i16);
            } else {
                // must disable duptable constant optimization here, as we default back to new table
                shape.hasConstants = false;
                last_key_val.clear();
                self.bytecode
                    .emit_abc(LuauOpcode::LOP_NEWTABLE, reg, encoded_hash_size, 0);
                self.bytecode.emit_aux(0);
            }
        } else {
            // Optimization: when the last element is `...`, let SETLIST allocate storage.
            let trailing_varargs = items.last().is_some_and(|last| {
                last.kind == ItemKind::List
                    && !unsafe { rtti::ast_node_as::<AstExprVarargs>(last.value as *mut _) }
                        .is_null()
            });
            LUAU_ASSERT!(!trailing_varargs || array_size > 0);

            let array_allocation = array_size
                .saturating_sub(u32::from(trailing_varargs))
                .saturating_add(index_size);

            if hash_size == 0 {
                self.bytecode
                    .add_debug_remark(format_args!("allocation: table array {}", array_allocation));
            } else if array_allocation == 0 {
                self.bytecode
                    .add_debug_remark(format_args!("allocation: table hash {}", hash_size));
            } else {
                self.bytecode.add_debug_remark(format_args!(
                    "allocation: table hash {} array {}",
                    hash_size, array_allocation
                ));
            }

            self.bytecode
                .emit_abc(LuauOpcode::LOP_NEWTABLE, reg, encoded_hash_size, 0);
            self.bytecode.emit_aux(array_allocation);
        }

        let array_chunk_size = core::cmp::min(16u32, array_size);
        let array_chunk_reg = self.alloc_reg(expr as *mut _, array_chunk_size)?;
        let mut array_chunk_current: u32 = 0;
        let mut array_index: u32 = 1;
        let mut mult_ret = false;

        let item_count = items.len();
        for (i, item) in items.iter().enumerate() {
            let key = item.key;
            let value = item.value;

            if last_key_val.size() > 0 && !key.is_null() {
                if let Some(key_cid) = unsafe {
                    rtti::ast_node_as::<AstExprConstantString>(key as *mut _)
                        .as_ref()
                        .map(|ckey_ref| {
                            with_ast_array_bytes(ckey_ref.value, |bytes| {
                                self.bytecode.add_constant_string_bytes(bytes)
                            })
                        })
                } {
                    if let Some(&value_cid) = last_key_val.get(&key_cid) {
                        // do not generate assignments for constants
                        if value_cid >= 0 {
                            continue;
                        }
                    }
                }
            }

            // some key/value pairs don't require compiling the expressions, set up line info here
            self.set_debug_line_ast_node(value as *mut nux_luau_ast::records::ast_node::AstNode);

            if self.options.coverage_level >= 2 {
                self.bytecode.emit_abc(LuauOpcode::LOP_COVERAGE, 0, 0, 0);
            }

            // flush array chunk on overflow or before hash keys to maintain insertion order
            if array_chunk_current > 0
                && (!key.is_null() || array_chunk_current == array_chunk_size)
            {
                self.bytecode.emit_abc(
                    LuauOpcode::LOP_SETLIST,
                    reg,
                    array_chunk_reg,
                    array_chunk_current.wrapping_add(1) as u8,
                );
                self.bytecode.emit_aux(array_index);
                array_index = array_index.saturating_add(array_chunk_current);
                array_chunk_current = 0;
            }

            if !key.is_null() {
                // items with a key are set via SETTABLE/SETTABLEKS/SETTABLEN
                let saved_item_reg_top = self.reg_top;
                let lv = self.compile_l_value_index(reg, key)?;
                let rv = self.compile_expr_auto(value)?;
                self.compile_assign(&lv, rv, core::ptr::null_mut())?;
                self.reg_top = saved_item_reg_top;
            } else {
                // items without a key are set via SETLIST to init large arrays quickly
                let temp = u32::from(array_chunk_reg).wrapping_add(array_chunk_current) as u8;
                if i.saturating_add(1) == item_count {
                    mult_ret = self.compile_expr_temp_mult_ret(value, temp)?;
                } else {
                    self.compile_expr_temp_top(value, temp)?;
                }
                array_chunk_current = array_chunk_current.saturating_add(1);
            }
        }

        // flush last array chunk; needs multret handling if the last expression was multret
        if array_chunk_current != 0 {
            self.bytecode.emit_abc(
                LuauOpcode::LOP_SETLIST,
                reg,
                array_chunk_reg,
                if mult_ret {
                    0
                } else {
                    array_chunk_current.wrapping_add(1) as u8
                },
            );
            self.bytecode.emit_aux(array_index);
        }

        if target != reg {
            self.bytecode.emit_abc(LuauOpcode::LOP_MOVE, target, reg, 0);
        }

        self.reg_top = saved_reg_top;
        Ok(())
    }
}
