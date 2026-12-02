use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use glass_easel_template_compiler::parse::expr::{ArrayFieldKind, Expression, ObjectFieldKind};
use glass_easel_template_compiler::parse::tag::{
    ClassAttribute, Element, ElementKind, Node, Script, StyleAttribute, Value,
};
use glass_easel_template_compiler::parse::{parse, ParseErrorKind, ParseErrorLevel};
use serde::{Deserialize, Serialize};

use super::project::resolve_rel_path;
use super::Diagnostic;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WxsTagIr {
    pub module: String,
    pub src: Option<String>,
    pub inline: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WxmlFileIr {
    pub imports: Vec<String>,
    pub wxs: Vec<WxsTagIr>,
    pub sub_templates: BTreeMap<String, Vec<WxmlNodeIr>>,
    pub nodes: Vec<WxmlNodeIr>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ArrayItemIr {
    pub spread: bool,
    pub expr: ExprIr,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ObjectFieldIr {
    pub key: Option<String>,
    pub expr: ExprIr,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ExprIr {
    Lit { value: serde_json::Value },
    Var { name: String },
    Member { obj: Box<ExprIr>, prop: String },
    Index { obj: Box<ExprIr>, index: Box<ExprIr> },
    Call { callee: Box<ExprIr>, args: Vec<ExprIr> },
    Unary { operator: String, arg: Box<ExprIr> },
    Binary { operator: String, left: Box<ExprIr>, right: Box<ExprIr> },
    Cond { test: Box<ExprIr>, cons: Box<ExprIr>, alt: Box<ExprIr> },
    Array { items: Vec<ArrayItemIr> },
    Object { fields: Vec<ObjectFieldIr> },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum InterpPartIr {
    Lit { v: String },
    Expr { e: ExprIr },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ValueIr {
    Static { value: String },
    Expr { expr: ExprIr },
    Interp { parts: Vec<InterpPartIr> },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ForSpecIr {
    pub list: ValueIr,
    pub item: String,
    pub index: String,
    pub key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EventBindingIr {
    pub name: String,
    pub handler: ValueIr,
    pub catch: bool,
    pub capture: bool,
    pub mut_bind: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WxmlNodeIr {
    Text {
        value: ValueIr,
    },
    Element {
        tag: String,
        attrs: BTreeMap<String, ValueIr>,
        dataset: BTreeMap<String, ValueIr>,
        events: Vec<EventBindingIr>,
        wx_if: Option<ValueIr>,
        wx_elif: Option<ValueIr>,
        wx_else: bool,
        wx_for: Option<ForSpecIr>,
        slot: Option<ValueIr>,
        children: Vec<WxmlNodeIr>,
    },
    TemplateRef {
        is_name: ValueIr,
        data: Option<ValueIr>,
        wx_if: Option<ValueIr>,
        wx_elif: Option<ValueIr>,
        wx_else: bool,
        wx_for: Option<ForSpecIr>,
    },
    Slot {
        name: Option<ValueIr>,
        children: Vec<WxmlNodeIr>,
    },
}

fn ensure_ext(dist_dir: &Path, resolved: String, ext: &str) -> String {
    if resolved.ends_with(ext) && dist_dir.join(&resolved).is_file() {
        return resolved;
    }
    if resolved.ends_with(ext) {
        resolved
    } else {
        format!("{}{}", resolved, ext)
    }
}

pub fn compile_wxml_file(
    dist_dir: &Path,
    rel_path: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<WxmlFileIr> {
    let mut include_stack = Vec::new();
    compile_wxml_recursive(dist_dir, rel_path, &mut include_stack, diagnostics)
}

pub fn compile_wxml_source(
    rel_path: &str,
    source: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> WxmlFileIr {
    let dummy_dir = Path::new(".");
    let mut stack = vec![rel_path.to_string()];
    compile_wxml_from_str(dummy_dir, rel_path, source, &mut stack, diagnostics, false)
}

fn compile_wxml_recursive(
    dist_dir: &Path,
    rel_path: &str,
    include_stack: &mut Vec<String>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<WxmlFileIr> {
    if include_stack.iter().any(|p| p == rel_path) {
        diagnostics.push(Diagnostic::error(
            rel_path,
            1,
            1,
            format!("Circular <include> detected: {}", rel_path),
        ));
        return None;
    }

    let full_path = dist_dir.join(rel_path);
    let source = match fs::read_to_string(&full_path) {
        Ok(s) => s,
        Err(err) => {
            diagnostics.push(Diagnostic::error(
                rel_path,
                1,
                1,
                format!("Failed to read WXML file {}: {}", rel_path, err),
            ));
            return None;
        }
    };

    include_stack.push(rel_path.to_string());
    let ir = compile_wxml_from_str(dist_dir, rel_path, &source, include_stack, diagnostics, true);
    include_stack.pop();
    Some(ir)
}

struct CompileCtx<'a> {
    dist_dir: &'a Path,
    file_rel: &'a str,
    resolve_includes: bool,
    include_stack: &'a mut Vec<String>,
    diagnostics: &'a mut Vec<Diagnostic>,
    merged_imports: Vec<String>,
    merged_wxs: Vec<WxsTagIr>,
    merged_sub_templates: BTreeMap<String, Vec<WxmlNodeIr>>,
}

impl<'a> CompileCtx<'a> {
    fn push_import(&mut self, path: String) {
        if !self.merged_imports.contains(&path) {
            self.merged_imports.push(path);
        }
    }

    fn push_wxs(&mut self, tag: WxsTagIr) {
        if !self.merged_wxs.iter().any(|w| w.module == tag.module) {
            self.merged_wxs.push(tag);
        }
    }
}

fn compile_wxml_from_str(
    dist_dir: &Path,
    rel_path: &str,
    source: &str,
    include_stack: &mut Vec<String>,
    diagnostics: &mut Vec<Diagnostic>,
    resolve_includes: bool,
) -> WxmlFileIr {
    let (template, parse_state) = parse(rel_path, source);

    for err in parse_state.warnings() {
        let level = match err.level() {
            ParseErrorLevel::Error | ParseErrorLevel::Fatal => Some("error"),
            ParseErrorLevel::Warn => {
                if matches!(
                    err.kind,
                    ParseErrorKind::MissingEndTag | ParseErrorKind::InvalidEndTag
                ) {
                    Some("error")
                } else {
                    Some("warning")
                }
            }
            ParseErrorLevel::Note => None,
        };
        if let Some(level) = level {
            diagnostics.push(Diagnostic {
                level: level.to_string(),
                file: rel_path.to_string(),
                line: err.location.start.line + 1,
                column: err.location.start.utf16_col + 1,
                message: err.kind.to_string(),
            });
        }
    }

    let mut ctx = CompileCtx {
        dist_dir,
        file_rel: rel_path,
        resolve_includes,
        include_stack,
        diagnostics,
        merged_imports: Vec::new(),
        merged_wxs: Vec::new(),
        merged_sub_templates: BTreeMap::new(),
    };

    for imp in &template.globals.imports {
        let resolved = resolve_rel_path(rel_path, &imp.src.name);
        let norm = ensure_ext(dist_dir, resolved, ".wxml");
        ctx.push_import(norm);
    }

    let mut base_scopes: Vec<String> = Vec::new();
    for script in &template.globals.scripts {
        match script {
            Script::Inline {
                module_name,
                content,
                ..
            } => {
                let name = module_name.name.to_string();
                base_scopes.push(name.clone());
                ctx.push_wxs(WxsTagIr {
                    module: name,
                    src: None,
                    inline: Some(content.clone()),
                });
            }
            Script::GlobalRef {
                module_name, src, ..
            } => {
                let name = module_name.name.to_string();
                base_scopes.push(name.clone());
                let resolved = resolve_rel_path(rel_path, &src.name);
                let norm = ensure_ext(dist_dir, resolved, ".wxs");
                ctx.push_wxs(WxsTagIr {
                    module: name,
                    src: Some(norm),
                    inline: None,
                });
            }
            _ => {}
        }
    }

    for sub in &template.globals.sub_templates {
        let mut scopes = base_scopes.clone();
        let nodes = convert_nodes(&sub.content, &mut scopes, &mut ctx);
        ctx.merged_sub_templates
            .insert(sub.name.name.to_string(), nodes);
    }

    let mut scopes = base_scopes;
    let nodes = convert_nodes(&template.content, &mut scopes, &mut ctx);

    WxmlFileIr {
        imports: ctx.merged_imports,
        wxs: ctx.merged_wxs,
        sub_templates: ctx.merged_sub_templates,
        nodes,
    }
}

fn convert_nodes(
    nodes: &[Node],
    scopes: &mut Vec<String>,
    ctx: &mut CompileCtx<'_>,
) -> Vec<WxmlNodeIr> {
    let mut out = Vec::new();
    for node in nodes {
        match node {
            Node::Text(val) => {
                out.push(WxmlNodeIr::Text {
                    value: convert_value(val, scopes),
                });
            }
            Node::Element(elem) => {
                convert_element(elem, scopes, ctx, &mut out);
            }
            Node::Comment(_) | Node::UnknownMetaTag(_) => {}
            _ => {}
        }
    }
    out
}

fn make_block_element(
    wx_if: Option<ValueIr>,
    wx_elif: Option<ValueIr>,
    wx_else: bool,
    wx_for: Option<ForSpecIr>,
    slot: Option<ValueIr>,
    children: Vec<WxmlNodeIr>,
) -> WxmlNodeIr {
    WxmlNodeIr::Element {
        tag: "block".to_string(),
        attrs: BTreeMap::new(),
        dataset: BTreeMap::new(),
        events: Vec::new(),
        wx_if,
        wx_elif,
        wx_else,
        wx_for,
        slot,
        children,
    }
}

fn has_control_flow(node: &WxmlNodeIr) -> bool {
    match node {
        WxmlNodeIr::Element {
            wx_if,
            wx_elif,
            wx_else,
            wx_for,
            ..
        }
        | WxmlNodeIr::TemplateRef {
            wx_if,
            wx_elif,
            wx_else,
            wx_for,
            ..
        } => wx_if.is_some() || wx_elif.is_some() || *wx_else || wx_for.is_some(),
        _ => false,
    }
}

fn convert_element(
    elem: &Element,
    scopes: &mut Vec<String>,
    ctx: &mut CompileCtx<'_>,
    out: &mut Vec<WxmlNodeIr>,
) {
    let prev_scope_len = scopes.len();
    if let Some(slot_refs) = elem.slot_value_refs() {
        for attr in slot_refs {
            scopes.push(attr.value.name.to_string());
        }
    }
    if let Some(let_vars) = elem.let_var_refs() {
        for attr in let_vars {
            scopes.push(attr.name.name.to_string());
        }
    }

    match &elem.kind {
        ElementKind::Normal {
            tag_name,
            attributes,
            class,
            style,
            children,
            common,
            ..
        } => {
            let mut attrs = BTreeMap::new();
            let mut dataset = BTreeMap::new();
            let mut events = Vec::new();

            if let Some((_, id_val)) = &common.id {
                attrs.insert("id".to_string(), convert_value(id_val, scopes));
            }

            if let Some(class_ir) = convert_class_attr(class, scopes) {
                attrs.insert("class".to_string(), class_ir);
            }

            if let Some(style_ir) = convert_style_attr(style, scopes) {
                attrs.insert("style".to_string(), style_ir);
            }

            for attr in attributes {
                let name = attr.name.name.as_str();
                if let Some((ev_name, catch, capture, mut_bind)) = parse_uncolonized_event(name) {
                    let handler = attr
                        .value
                        .as_ref()
                        .map(|v| convert_value(v, scopes))
                        .unwrap_or_else(|| ValueIr::Static {
                            value: String::new(),
                            });
                    events.push(EventBindingIr {
                        name: ev_name,
                        handler,
                        catch,
                        capture,
                        mut_bind,
                    });
                } else {
                    let val_ir = match &attr.value {
                        Some(v) => convert_value(v, scopes),
                        None => ValueIr::Expr {
                            expr: ExprIr::Lit {
                                value: serde_json::Value::Bool(true),
                            },
                        },
                    };
                    attrs.insert(name.to_string(), val_ir);
                }
            }

            for data_attr in &common.data {
                let val_ir = match &data_attr.value {
                    Some(v) => convert_value(v, scopes),
                    None => ValueIr::Expr {
                        expr: ExprIr::Lit {
                            value: serde_json::Value::Bool(true),
                        },
                    },
                };
                dataset.insert(data_attr.name.name.to_string(), val_ir);
            }

            for ev in &common.event_bindings {
                let handler = ev
                    .value
                    .as_ref()
                    .map(|v| convert_value(v, scopes))
                    .unwrap_or_else(|| ValueIr::Static {
                        value: String::new(),
                    });
                events.push(EventBindingIr {
                    name: ev.name.name.to_string(),
                    handler,
                    catch: ev.is_catch,
                    capture: ev.is_capture,
                    mut_bind: ev.is_mut,
                });
            }

            let slot = common.slot.as_ref().map(|(_, v)| convert_value(v, scopes));
            let ir_children = convert_nodes(children, scopes, ctx);

            out.push(WxmlNodeIr::Element {
                tag: tag_name.name.to_string(),
                attrs,
                dataset,
                events,
                wx_if: None,
                wx_elif: None,
                wx_else: false,
                wx_for: None,
                slot,
                children: ir_children,
            });
        }
        ElementKind::Pure { children, slot, .. } => {
            let slot_ir = slot.as_ref().map(|(_, v)| convert_value(v, scopes));
            let ir_children = convert_nodes(children, scopes, ctx);
            out.push(make_block_element(
                None,
                None,
                false,
                None,
                slot_ir,
                ir_children,
            ));
        }
        ElementKind::For {
            list,
            item_name,
            index_name,
            key,
            children,
            ..
        } => {
            let list_ir = convert_value(&list.1, scopes);
            let item = item_name.1.name.to_string();
            let index = index_name.1.name.to_string();
            let key_opt = if key.1.name.is_empty() {
                None
            } else {
                Some(key.1.name.to_string())
            };
            let for_spec = ForSpecIr {
                list: list_ir,
                item: item.clone(),
                index: index.clone(),
                key: key_opt,
            };

            scopes.push(item);
            scopes.push(index);
            let mut ir_children = convert_nodes(children, scopes, ctx);

            if ir_children.len() == 1 && !has_control_flow(&ir_children[0]) {
                match &mut ir_children[0] {
                    WxmlNodeIr::Element { wx_for, .. }
                    | WxmlNodeIr::TemplateRef { wx_for, .. } => {
                        *wx_for = Some(for_spec);
                        out.push(ir_children.remove(0));
                    }
                    _ => {
                        out.push(make_block_element(
                            None,
                            None,
                            false,
                            Some(for_spec),
                            None,
                            ir_children,
                        ));
                    }
                }
            } else {
                out.push(make_block_element(
                    None,
                    None,
                    false,
                    Some(for_spec),
                    None,
                    ir_children,
                ));
            }
        }
        ElementKind::If {
            branches,
            else_branch,
            ..
        } => {
            for (idx, (_, cond_val, branch_children)) in branches.iter().enumerate() {
                let cond_ir = convert_value(cond_val, scopes);
                let mut ir_children = convert_nodes(branch_children, scopes, ctx);
                let is_first = idx == 0;

                if ir_children.len() == 1 && !has_control_flow(&ir_children[0]) {
                    match &mut ir_children[0] {
                        WxmlNodeIr::Element { wx_if, wx_elif, .. }
                        | WxmlNodeIr::TemplateRef { wx_if, wx_elif, .. } => {
                            if is_first {
                                *wx_if = Some(cond_ir);
                            } else {
                                *wx_elif = Some(cond_ir);
                            }
                            out.push(ir_children.remove(0));
                            continue;
                        }
                        _ => {}
                    }
                }

                if is_first {
                    out.push(make_block_element(
                        Some(cond_ir),
                        None,
                        false,
                        None,
                        None,
                        ir_children,
                    ));
                } else {
                    out.push(make_block_element(
                        None,
                        Some(cond_ir),
                        false,
                        None,
                        None,
                        ir_children,
                    ));
                }
            }

            if let Some((_, else_children)) = else_branch {
                let mut ir_children = convert_nodes(else_children, scopes, ctx);
                if ir_children.len() == 1 && !has_control_flow(&ir_children[0]) {
                    match &mut ir_children[0] {
                        WxmlNodeIr::Element { wx_else, .. }
                        | WxmlNodeIr::TemplateRef { wx_else, .. } => {
                            *wx_else = true;
                            out.push(ir_children.remove(0));
                            scopes.truncate(prev_scope_len);
                            return;
                        }
                        _ => {}
                    }
                }
                out.push(make_block_element(
                    None,
                    None,
                    true,
                    None,
                    None,
                    ir_children,
                ));
            }
        }
        ElementKind::TemplateRef { target, data, .. } => {
            let is_name = convert_value(&target.1, scopes);
            let data_ir = if data.1.is_empty() {
                None
            } else {
                Some(convert_value(&data.1, scopes))
            };
            out.push(WxmlNodeIr::TemplateRef {
                is_name,
                data: data_ir,
                wx_if: None,
                wx_elif: None,
                wx_else: false,
                wx_for: None,
            });
        }
        ElementKind::Include { path, .. } => {
            let resolved = resolve_rel_path(ctx.file_rel, &path.1.name);
            let target_rel = ensure_ext(ctx.dist_dir, resolved, ".wxml");
            if ctx.resolve_includes {
                if let Some(included) = compile_wxml_recursive(
                    ctx.dist_dir,
                    &target_rel,
                    ctx.include_stack,
                    ctx.diagnostics,
                ) {
                    for imp in included.imports {
                        ctx.push_import(imp);
                    }
                    for wxs in included.wxs {
                        ctx.push_wxs(wxs);
                    }
                    for (k, v) in included.sub_templates {
                        ctx.merged_sub_templates.entry(k).or_insert(v);
                    }
                    out.extend(included.nodes);
                }
            }
        }
        ElementKind::Slot { name, .. } => {
            let slot_name = if name.1.is_empty() {
                None
            } else {
                Some(convert_value(&name.1, scopes))
            };
            out.push(WxmlNodeIr::Slot {
                name: slot_name,
                children: Vec::new(),
            });
        }
        _ => {}
    }

    scopes.truncate(prev_scope_len);
}

fn parse_uncolonized_event(attr_name: &str) -> Option<(String, bool, bool, bool)> {
    const PREFIXES: &[(&str, bool, bool, bool)] = &[
        ("capture-mut-bind", false, true, true),
        ("capture-catch", true, true, false),
        ("capture-bind", false, true, false),
        ("mut-bind", false, false, true),
        ("catch", true, false, false),
        ("bind", false, false, false),
    ];
    for &(prefix, catch, capture, mut_bind) in PREFIXES {
        if let Some(rest) = attr_name.strip_prefix(prefix) {
            let ev = rest.strip_prefix('-').unwrap_or(rest);
            if !ev.is_empty() {
                return Some((ev.to_string(), catch, capture, mut_bind));
            }
        }
    }
    None
}

fn convert_class_attr(class: &ClassAttribute, scopes: &[String]) -> Option<ValueIr> {
    match class {
        ClassAttribute::None => None,
        ClassAttribute::String(_, val) => Some(convert_value(val, scopes)),
        ClassAttribute::Multiple(items) => {
            if items.is_empty() {
                return None;
            }
            let mut parts: Vec<InterpPartIr> = Vec::new();
            for (idx, (_, ident, cond_val)) in items.iter().enumerate() {
                if idx > 0 {
                    parts.push(InterpPartIr::Lit {
                        v: " ".to_string(),
                    });
                }
                match cond_val {
                    None => parts.push(InterpPartIr::Lit {
                        v: ident.name.to_string(),
                    }),
                    Some(v) => {
                        let expr = match convert_value(v, scopes) {
                            ValueIr::Static { value } => ExprIr::Lit {
                                value: serde_json::Value::Bool(!value.is_empty()),
                            },
                            ValueIr::Expr { expr } => expr,
                            ValueIr::Interp { parts: p } => interp_parts_to_expr(&p),
                        };
                        parts.push(InterpPartIr::Expr {
                            e: ExprIr::Cond {
                                test: Box::new(expr),
                                cons: Box::new(ExprIr::Lit {
                                    value: serde_json::Value::String(ident.name.to_string()),
                                }),
                                alt: Box::new(ExprIr::Lit {
                                    value: serde_json::Value::String(String::new()),
                                }),
                            },
                        });
                    }
                }
            }
            Some(collapse_interp_parts(parts))
        }
        _ => None,
    }
}

fn convert_style_attr(style: &StyleAttribute, scopes: &[String]) -> Option<ValueIr> {
    match style {
        StyleAttribute::None => None,
        StyleAttribute::String(_, val) => Some(convert_value(val, scopes)),
        StyleAttribute::Multiple(items) => {
            if items.is_empty() {
                return None;
            }
            let mut parts: Vec<InterpPartIr> = Vec::new();
            for (_, ident, val) in items {
                parts.push(InterpPartIr::Lit {
                    v: format!("{}:", ident.name),
                });
                match convert_value(val, scopes) {
                    ValueIr::Static { value } => parts.push(InterpPartIr::Lit { v: value }),
                    ValueIr::Expr { expr } => parts.push(InterpPartIr::Expr { e: expr }),
                    ValueIr::Interp { parts: inner } => parts.extend(inner),
                }
                parts.push(InterpPartIr::Lit {
                    v: ";".to_string(),
                });
            }
            Some(collapse_interp_parts(parts))
        }
        _ => None,
    }
}

fn interp_parts_to_expr(parts: &[InterpPartIr]) -> ExprIr {
    let mut acc: Option<ExprIr> = None;
    for part in parts {
        let next = match part {
            InterpPartIr::Lit { v } => ExprIr::Lit {
                value: serde_json::Value::String(v.clone()),
            },
            InterpPartIr::Expr { e } => e.clone(),
        };
        acc = Some(match acc {
            None => next,
            Some(prev) => ExprIr::Binary {
                operator: "+".to_string(),
                left: Box::new(prev),
                right: Box::new(next),
            },
        });
    }
    acc.unwrap_or(ExprIr::Lit {
        value: serde_json::Value::String(String::new()),
    })
}

fn collapse_interp_parts(parts: Vec<InterpPartIr>) -> ValueIr {
    let mut merged: Vec<InterpPartIr> = Vec::new();
    for part in parts {
        match part {
            InterpPartIr::Lit { v } => {
                if v.is_empty() {
                    continue;
                }
                if let Some(InterpPartIr::Lit { v: prev }) = merged.last_mut() {
                    prev.push_str(&v);
                } else {
                    merged.push(InterpPartIr::Lit { v });
                }
            }
            InterpPartIr::Expr { e } => {
                merged.push(InterpPartIr::Expr { e });
            }
        }
    }

    if merged.is_empty() {
        ValueIr::Static {
            value: String::new(),
        }
    } else if merged.len() == 1 {
        match merged.remove(0) {
            InterpPartIr::Lit { v } => ValueIr::Static { value: v },
            InterpPartIr::Expr { e } => ValueIr::Interp {
                parts: vec![InterpPartIr::Expr { e }],
            },
        }
    } else {
        ValueIr::Interp { parts: merged }
    }
}

fn has_interp_marker(expr: &Expression) -> bool {
    match expr {
        Expression::ToStringWithoutUndefined { .. } => true,
        Expression::Plus { left, right, .. } => {
            has_interp_marker(left) || has_interp_marker(right)
        }
        _ => false,
    }
}

fn collect_interp_parts(expr: &Expression, scopes: &[String], out: &mut Vec<InterpPartIr>) {
    match expr {
        Expression::LitStr { value, .. } => {
            out.push(InterpPartIr::Lit {
                v: value.to_string(),
            });
        }
        Expression::ToStringWithoutUndefined { value, .. } => {
            out.push(InterpPartIr::Expr {
                e: convert_expr(value, scopes),
            });
        }
        Expression::Plus { left, right, .. }
            if has_interp_marker(left) || has_interp_marker(right) =>
        {
            collect_interp_parts(left, scopes, out);
            collect_interp_parts(right, scopes, out);
        }
        other => {
            out.push(InterpPartIr::Expr {
                e: convert_expr(other, scopes),
            });
        }
    }
}

pub fn convert_value(val: &Value, scopes: &[String]) -> ValueIr {
    match val {
        Value::Static { value, .. } => ValueIr::Static {
            value: value.to_string(),
        },
        Value::Dynamic { expression, .. } => {
            if has_interp_marker(expression) {
                let mut parts = Vec::new();
                collect_interp_parts(expression, scopes, &mut parts);
                collapse_interp_parts(parts)
            } else {
                ValueIr::Expr {
                    expr: convert_expr(expression, scopes),
                }
            }
        }
        _ => ValueIr::Static {
            value: String::new(),
        },
    }
}

pub fn convert_expr(expr: &Expression, scopes: &[String]) -> ExprIr {
    match expr {
        Expression::ScopeRef { index, .. } => ExprIr::Var {
            name: scopes.get(*index).cloned().unwrap_or_default(),
        },
        Expression::DataField { name, .. } => ExprIr::Var {
            name: name.to_string(),
        },
        Expression::ToStringWithoutUndefined { value, .. } => convert_expr(value, scopes),
        Expression::LitUndefined { .. } => ExprIr::Var {
            name: "undefined".to_string(),
        },
        Expression::LitNull { .. } => ExprIr::Lit {
            value: serde_json::Value::Null,
        },
        Expression::LitStr { value, .. } => ExprIr::Lit {
            value: serde_json::Value::String(value.to_string()),
        },
        Expression::LitInt { value, .. } => ExprIr::Lit {
            value: serde_json::json!(value),
        },
        Expression::LitFloat { value, .. } => ExprIr::Lit {
            value: serde_json::Number::from_f64(*value)
                .map(serde_json::Value::Number)
                .unwrap_or(serde_json::Value::Null),
        },
        Expression::LitBool { value, .. } => ExprIr::Lit {
            value: serde_json::Value::Bool(*value),
        },
        Expression::LitObj { fields, .. } => ExprIr::Object {
            fields: fields
                .iter()
                .map(|f| match f {
                    ObjectFieldKind::Named { name, value, .. } => ObjectFieldIr {
                        key: Some(name.to_string()),
                        expr: convert_expr(value, scopes),
                    },
                    ObjectFieldKind::Spread { value, .. } => ObjectFieldIr {
                        key: None,
                        expr: convert_expr(value, scopes),
                    },
                })
                .collect(),
        },
        Expression::LitArr { fields, .. } => ExprIr::Array {
            items: fields
                .iter()
                .map(|item| match item {
                    ArrayFieldKind::Normal { value } => ArrayItemIr {
                        spread: false,
                        expr: convert_expr(value, scopes),
                    },
                    ArrayFieldKind::Spread { value, .. } => ArrayItemIr {
                        spread: true,
                        expr: convert_expr(value, scopes),
                    },
                    ArrayFieldKind::EmptySlot => ArrayItemIr {
                        spread: false,
                        expr: ExprIr::Var {
                            name: "undefined".to_string(),
                        },
                    },
                })
                .collect(),
        },
        Expression::StaticMember {
            obj, field_name, ..
        } => ExprIr::Member {
            obj: Box::new(convert_expr(obj, scopes)),
            prop: field_name.to_string(),
        },
        Expression::DynamicMember {
            obj, field_name, ..
        } => ExprIr::Index {
            obj: Box::new(convert_expr(obj, scopes)),
            index: Box::new(convert_expr(field_name, scopes)),
        },
        Expression::FuncCall { func, args, .. } => ExprIr::Call {
            callee: Box::new(convert_expr(func, scopes)),
            args: args.iter().map(|a| convert_expr(a, scopes)).collect(),
        },
        Expression::Reverse { value, .. } => unary("!", value, scopes),
        Expression::BitReverse { value, .. } => unary("~", value, scopes),
        Expression::Positive { value, .. } => unary("+", value, scopes),
        Expression::Negative { value, .. } => unary("-", value, scopes),
        Expression::TypeOf { value, .. } => unary("typeof", value, scopes),
        Expression::Void { value, .. } => unary("void", value, scopes),
        Expression::Multiply { left, right, .. } => binary("*", left, right, scopes),
        Expression::Divide { left, right, .. } => binary("/", left, right, scopes),
        Expression::Remainer { left, right, .. } => binary("%", left, right, scopes),
        Expression::Plus { left, right, .. } => binary("+", left, right, scopes),
        Expression::Minus { left, right, .. } => binary("-", left, right, scopes),
        Expression::LeftShift { left, right, .. } => binary("<<", left, right, scopes),
        Expression::RightShift { left, right, .. } => binary(">>", left, right, scopes),
        Expression::UnsignedRightShift { left, right, .. } => binary(">>>", left, right, scopes),
        Expression::Lt { left, right, .. } => binary("<", left, right, scopes),
        Expression::Gt { left, right, .. } => binary(">", left, right, scopes),
        Expression::Lte { left, right, .. } => binary("<=", left, right, scopes),
        Expression::Gte { left, right, .. } => binary(">=", left, right, scopes),
        Expression::InstanceOf { left, right, .. } => binary("instanceof", left, right, scopes),
        Expression::Eq { left, right, .. } => binary("==", left, right, scopes),
        Expression::Ne { left, right, .. } => binary("!=", left, right, scopes),
        Expression::EqFull { left, right, .. } => binary("===", left, right, scopes),
        Expression::NeFull { left, right, .. } => binary("!==", left, right, scopes),
        Expression::BitAnd { left, right, .. } => binary("&", left, right, scopes),
        Expression::BitXor { left, right, .. } => binary("^", left, right, scopes),
        Expression::BitOr { left, right, .. } => binary("|", left, right, scopes),
        Expression::LogicAnd { left, right, .. } => binary("&&", left, right, scopes),
        Expression::LogicOr { left, right, .. } => binary("||", left, right, scopes),
        Expression::NullishCoalescing { left, right, .. } => binary("??", left, right, scopes),
        Expression::Cond {
            cond,
            true_br,
            false_br,
            ..
        } => ExprIr::Cond {
            test: Box::new(convert_expr(cond, scopes)),
            cons: Box::new(convert_expr(true_br, scopes)),
            alt: Box::new(convert_expr(false_br, scopes)),
        },
        _ => ExprIr::Var {
            name: "undefined".to_string(),
        },
    }
}

fn unary(op: &str, value: &Expression, scopes: &[String]) -> ExprIr {
    ExprIr::Unary {
        operator: op.to_string(),
        arg: Box::new(convert_expr(value, scopes)),
    }
}

fn binary(op: &str, left: &Expression, right: &Expression, scopes: &[String]) -> ExprIr {
    ExprIr::Binary {
        operator: op.to_string(),
        left: Box::new(convert_expr(left, scopes)),
        right: Box::new(convert_expr(right, scopes)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn test_taro3_template_wxs_and_events() {
        let src = r#"
            <import src="../../base.wxml" />
            <wxs module="xs" src="../../utils.wxs" />
            <wxs module="inlineMod">exports.add = function(a, b) { return a + b; };</wxs>
            <view id="root" class="box {{active ? 'on' : ''}}" data-user-id="{{uid}}" bindtap="eh" catch:touchmove="stopMove">
                <block wx:if="{{show}}">
                    <template is="{{xs.b(item.nn, 'tmpl_0_')}}" data="{{i: item, ...extra}}" />
                </block>
                <view wx:elif="{{alt}}">Alt</view>
                <view wx:else>Fallback</view>
                <view wx:for="{{items}}" wx:for-item="row" wx:for-index="idx" wx:key="id">{{idx}}: {{row.name}}</view>
                <slot name="header"></slot>
            </view>
        "#;
        let mut diags = Vec::new();
        let ir = compile_wxml_source("pages/index/index.wxml", src, &mut diags);
        assert!(diags.is_empty(), "unexpected diagnostics: {:?}", diags);
        assert_eq!(ir.imports, vec!["base.wxml"]);
        assert_eq!(ir.wxs.len(), 2);
        assert_eq!(ir.wxs[0].module, "xs");
        assert_eq!(ir.wxs[0].src.as_deref(), Some("utils.wxs"));
        assert_eq!(ir.wxs[1].module, "inlineMod");
        assert!(ir.wxs[1].inline.is_some());

        let WxmlNodeIr::Element { tag, attrs, dataset, events, children, .. } = &ir.nodes[0] else {
            panic!("expected root Element");
        };
        assert_eq!(tag, "view");
        assert!(matches!(attrs.get("class"), Some(ValueIr::Interp { .. })));
        assert!(dataset.contains_key("userId"));
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].name, "tap");
        assert!(!events[0].catch);
        assert_eq!(events[1].name, "touchmove");
        assert!(events[1].catch);

        // wx:if -> TemplateRef, wx:elif -> Element, wx:else -> Element, wx:for -> Element, slot -> Slot
        assert!(matches!(&children[0], WxmlNodeIr::TemplateRef { wx_if: Some(_), data: Some(_), .. }));
        assert!(matches!(&children[1], WxmlNodeIr::Element { wx_elif: Some(_), .. }));
        assert!(matches!(&children[2], WxmlNodeIr::Element { wx_else: true, .. }));
        assert!(matches!(
            &children[3],
            WxmlNodeIr::Element {
                wx_for: Some(ForSpecIr { item, index, key: Some(k), .. }),
                ..
            } if item == "row" && index == "idx" && k == "id"
        ));
        assert!(matches!(&children[4], WxmlNodeIr::Slot { name: Some(_), .. }));
    }

    #[test]
    fn test_single_plus_expr_not_misclassified_as_interp() {
        let src = r#"<text>{{'a' + name}}</text>"#;
        let mut diags = Vec::new();
        let ir = compile_wxml_source("index.wxml", src, &mut diags);
        let WxmlNodeIr::Element { children, .. } = &ir.nodes[0] else {
            panic!("expected element");
        };
        let WxmlNodeIr::Text { value } = &children[0] else {
            panic!("expected text");
        };
        assert!(matches!(value, ValueIr::Expr { expr: ExprIr::Binary { operator, .. } } if operator == "+"));
    }

    #[test]
    fn test_recursive_include_inlining() {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("wx_lite_wxml_inc_{}", nanos));
        fs::create_dir_all(dir.join("partials")).unwrap();
        fs::write(dir.join("partials/header.wxml"), "<view class=\"hdr\">Header</view>").unwrap();
        fs::write(dir.join("index.wxml"), "<view><include src=\"./partials/header.wxml\" /></view>").unwrap();

        let mut diags = Vec::new();
        let ir = compile_wxml_file(&dir, "index.wxml", &mut diags).unwrap();
        assert!(diags.is_empty(), "unexpected diagnostics: {:?}", diags);
        let WxmlNodeIr::Element { children, .. } = &ir.nodes[0] else {
            panic!("expected root view");
        };
        assert!(matches!(&children[0], WxmlNodeIr::Element { tag, .. } if tag == "view"));
        let _ = fs::remove_dir_all(&dir);
    }
}
