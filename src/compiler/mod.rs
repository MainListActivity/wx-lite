pub mod project;
pub mod wxml;
pub mod wxss;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

pub use wxml::{
    ArrayItemIr, EventBindingIr, ExprIr, ForSpecIr, InterpPartIr, ObjectFieldIr, ValueIr,
    WxmlFileIr, WxmlNodeIr, WxsTagIr,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Diagnostic {
    pub level: String,
    pub file: String,
    pub line: u32,
    pub column: u32,
    pub message: String,
}

impl Diagnostic {
    pub fn error(file: impl Into<String>, line: u32, column: u32, message: impl Into<String>) -> Self {
        Self {
            level: "error".to_string(),
            file: file.into(),
            line,
            column,
            message: message.into(),
        }
    }

    pub fn warning(
        file: impl Into<String>,
        line: u32,
        column: u32,
        message: impl Into<String>,
    ) -> Self {
        Self {
            level: "warning".to_string(),
            file: file.into(),
            line,
            column,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TabBarItem {
    pub page_path: String,
    pub text: String,
    pub icon_path: Option<String>,
    pub selected_icon_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TabBarConfig {
    pub color: Option<String>,
    pub selected_color: Option<String>,
    pub background_color: Option<String>,
    pub list: Vec<TabBarItem>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct WindowConfig {
    pub navigation_bar_title_text: Option<String>,
    pub navigation_bar_background_color: Option<String>,
    pub navigation_bar_text_style: Option<String>,
    pub background_color: Option<String>,
    pub enable_pull_down_refresh: Option<bool>,
    pub navigation_style: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PageEntry {
    pub route: String,
    pub package_root: String,
    pub using_components: BTreeMap<String, String>,
    pub window: WindowConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ComponentEntry {
    pub path: String,
    pub using_components: BTreeMap<String, String>,
    pub style_isolation: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectSummary {
    pub dist_root: String,
    pub entry_page_path: String,
    pub pages: Vec<PageEntry>,
    pub components: BTreeMap<String, ComponentEntry>,
    pub subpackages: Vec<String>,
    pub tab_bar: Option<TabBarConfig>,
    pub global_window: WindowConfig,
    pub js_files: Vec<String>,
    pub wxs_files: Vec<String>,
    pub total_files: usize,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CheckReport {
    pub ok: bool,
    pub error_count: usize,
    pub warning_count: usize,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompiledBundle {
    pub project: ProjectSummary,
    pub app_css: String,
    pub page_css: BTreeMap<String, String>,
    pub templates: BTreeMap<String, WxmlFileIr>,
    pub wxs_modules: BTreeMap<String, String>,
    pub diagnostics: Vec<Diagnostic>,
}

pub fn inspect_dist(dist_dir: &Path) -> anyhow::Result<ProjectSummary> {
    let (summary, _diagnostics) = project::inspect_project(dist_dir)?;
    Ok(summary)
}

pub fn check_dist(dist_dir: &Path) -> anyhow::Result<CheckReport> {
    let mut diagnostics = Vec::new();
    match compile_dist_inner(dist_dir, &mut diagnostics) {
        Ok(_bundle) => {}
        Err(err) => {
            if diagnostics.is_empty() {
                diagnostics.push(Diagnostic::error("app.json", 1, 1, err.to_string()));
            }
        }
    }
    let error_count = diagnostics.iter().filter(|d| d.level == "error").count();
    let warning_count = diagnostics.iter().filter(|d| d.level == "warning").count();
    Ok(CheckReport {
        ok: error_count == 0,
        error_count,
        warning_count,
        diagnostics,
    })
}

pub fn compile_dist(dist_dir: &Path) -> anyhow::Result<CompiledBundle> {
    let mut diagnostics = Vec::new();
    compile_dist_inner(dist_dir, &mut diagnostics)
}

fn compile_dist_inner(
    dist_dir: &Path,
    diagnostics: &mut Vec<Diagnostic>,
) -> anyhow::Result<CompiledBundle> {
    let summary = project::inspect_project_collecting(dist_dir, diagnostics)?;

    // Check required entry files on pages & components
    for page in &summary.pages {
        let wxml_rel = format!("{}.wxml", page.route);
        let js_rel = format!("{}.js", page.route);
        if !dist_dir.join(&wxml_rel).is_file() {
            diagnostics.push(Diagnostic::error(
                &wxml_rel,
                1,
                1,
                format!("Missing page WXML file: {}", wxml_rel),
            ));
        }
        if !dist_dir.join(&js_rel).is_file() {
            diagnostics.push(Diagnostic::error(
                &js_rel,
                1,
                1,
                format!("Missing page JS file: {}", js_rel),
            ));
        }
    }

    for comp_path in summary.components.keys() {
        let wxml_rel = format!("{}.wxml", comp_path);
        let js_rel = format!("{}.js", comp_path);
        if !dist_dir.join(&wxml_rel).is_file() {
            diagnostics.push(Diagnostic::error(
                &wxml_rel,
                1,
                1,
                format!("Missing component WXML file: {}", wxml_rel),
            ));
        }
        if !dist_dir.join(&js_rel).is_file() {
            diagnostics.push(Diagnostic::error(
                &js_rel,
                1,
                1,
                format!("Missing component JS file: {}", js_rel),
            ));
        }
    }

    // Compile app.wxss
    let app_css = if dist_dir.join("app.wxss").is_file() {
        wxss::compile_wxss_file(dist_dir, "app.wxss", diagnostics)
    } else {
        String::new()
    };

    // Compile page & component .wxss files
    let mut page_css = BTreeMap::new();
    let mut unit_routes: BTreeSet<String> = BTreeSet::new();
    for page in &summary.pages {
        unit_routes.insert(page.route.clone());
    }
    for comp in summary.components.keys() {
        unit_routes.insert(comp.clone());
    }
    for route in &unit_routes {
        let wxss_rel = format!("{}.wxss", route);
        if dist_dir.join(&wxss_rel).is_file() {
            let css = wxss::compile_wxss_file(dist_dir, &wxss_rel, diagnostics);
            page_css.insert(route.clone(), css);
        }
    }

    // Compile all page & component WXML files + transitive <import> targets
    let mut templates = BTreeMap::new();
    let mut pending_wxml: Vec<String> = unit_routes
        .iter()
        .map(|r| format!("{}.wxml", r))
        .filter(|rel| dist_dir.join(rel).is_file())
        .collect();
    let mut queued: BTreeSet<String> = pending_wxml.iter().cloned().collect();

    while let Some(wxml_rel) = pending_wxml.pop() {
        if templates.contains_key(&wxml_rel) {
            continue;
        }
        if let Some(ir) = wxml::compile_wxml_file(dist_dir, &wxml_rel, diagnostics) {
            for imp in &ir.imports {
                if !queued.contains(imp) {
                    if dist_dir.join(imp).is_file() {
                        queued.insert(imp.clone());
                        pending_wxml.push(imp.clone());
                    } else {
                        diagnostics.push(Diagnostic::error(
                            &wxml_rel,
                            1,
                            1,
                            format!("Missing imported WXML file: {}", imp),
                        ));
                    }
                }
            }
            templates.insert(wxml_rel, ir);
        }
    }

    // Collect WXS module contents
    let mut wxs_modules = BTreeMap::new();
    for wxs_rel in &summary.wxs_files {
        if let Ok(content) = std::fs::read_to_string(dist_dir.join(wxs_rel)) {
            wxs_modules.insert(wxs_rel.clone(), content);
        }
    }
    for (wxml_rel, ir) in &templates {
        for tag in &ir.wxs {
            if let Some(src) = &tag.src {
                if !wxs_modules.contains_key(src) {
                    let full = dist_dir.join(src);
                    match std::fs::read_to_string(&full) {
                        Ok(content) => {
                            wxs_modules.insert(src.clone(), content);
                        }
                        Err(_) => {
                            diagnostics.push(Diagnostic::error(
                                wxml_rel,
                                1,
                                1,
                                format!("Missing WXS script file: {}", src),
                            ));
                        }
                    }
                }
            }
        }
    }

    Ok(CompiledBundle {
        project: summary,
        app_css,
        page_css,
        templates,
        wxs_modules,
        diagnostics: diagnostics.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDist {
        path: PathBuf,
    }

    impl TempDist {
        fn new(name: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!("wx_lite_test_{}_{}", name, nanos));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn write(&self, rel: &str, content: &str) {
            let full = self.path.join(rel);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(full, content).unwrap();
        }
    }

    impl Drop for TempDist {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn test_inspect_check_and_compile_valid_dist() {
        let dist = TempDist::new("valid");
        dist.write(
            "app.json",
            r##"{
                "pages": ["pages/index/index"],
                "subPackages": [{ "root": "pkgA", "pages": ["pages/detail/detail"] }],
                "entryPagePath": "pages/index/index",
                "window": {
                    "navigationBarTitleText": "Global Title",
                    "navigationBarBackgroundColor": "#ffffff"
                },
                "tabBar": {
                    "color": "#666666",
                    "selectedColor": "#07c160",
                    "list": [
                        { "pagePath": "pages/index/index", "text": "Home" }
                    ]
                }
            }"##,
        );
        dist.write("app.js", "App({});");
        dist.write("app.wxss", "page { background: #f5f5f5; }");
        dist.write("utils.wxs", "module.exports = { fmt: function(v){ return v; } };");
        dist.write(
            "base.wxml",
            r#"<template name="card"><view class="card">{{title}}</view></template>"#,
        );
        dist.write(
            "pages/index/index.json",
            r#"{
                "navigationBarTitleText": "Home",
                "usingComponents": { "my-badge": "/components/badge/badge" }
            }"#,
        );
        dist.write("pages/index/index.js", "Page({ data: { title: 'Hi' } });");
        dist.write("pages/index/index.wxss", ".title { font-size: 32rpx; }");
        dist.write(
            "pages/index/index.wxml",
            r#"<import src="../../base.wxml"/><wxs module="xs" src="../../utils.wxs"/><template is="card" data="{{title: xs.fmt(title)}}"/><my-badge />"#,
        );
        dist.write(
            "components/badge/badge.json",
            r#"{ "component": true, "styleIsolation": "apply-shared" }"#,
        );
        dist.write("components/badge/badge.js", "Component({});");
        dist.write("components/badge/badge.wxml", "<text>badge</text>");
        dist.write("pkgA/pages/detail/detail.json", "{}");
        dist.write("pkgA/pages/detail/detail.js", "Page({});");
        dist.write("pkgA/pages/detail/detail.wxml", "<view>Detail</view>");

        let summary = inspect_dist(&dist.path).unwrap();
        assert_eq!(summary.entry_page_path, "pages/index/index");
        assert_eq!(summary.pages.len(), 2);
        assert_eq!(summary.pages[0].window.navigation_bar_title_text.as_deref(), Some("Home"));
        assert_eq!(summary.pages[1].package_root, "pkgA");
        assert_eq!(summary.pages[1].route, "pkgA/pages/detail/detail");
        assert_eq!(
            summary.pages[0].using_components.get("my-badge").map(String::as_str),
            Some("components/badge/badge")
        );
        assert!(summary.components.contains_key("components/badge/badge"));
        assert_eq!(
            summary.components["components/badge/badge"].style_isolation.as_deref(),
            Some("apply-shared")
        );
        assert_eq!(summary.subpackages, vec!["pkgA"]);
        assert!(summary.tab_bar.is_some());
        assert_eq!(summary.wxs_files, vec!["utils.wxs"]);

        let report = check_dist(&dist.path).unwrap();
        assert!(report.ok, "expected ok report, got {:?}", report.diagnostics);
        assert_eq!(report.error_count, 0);

        let bundle = compile_dist(&dist.path).unwrap();
        assert!(bundle.app_css.contains(".wx-page-root, page"));
        assert!(bundle.page_css["pages/index/index"].contains("calc(var(--wx-rpx, 0.5px) * 32)"));
        assert!(bundle.templates.contains_key("pages/index/index.wxml"));
        assert!(bundle.templates.contains_key("base.wxml"));
        assert!(bundle.templates.contains_key("components/badge/badge.wxml"));
        assert!(bundle.wxs_modules.contains_key("utils.wxs"));
    }

    #[test]
    fn test_check_dist_reports_missing_files_and_broken_wxml() {
        let missing_app = TempDist::new("missing_app");
        let report = check_dist(&missing_app.path).unwrap();
        assert!(!report.ok);
        assert!(report.error_count >= 1);

        let broken = TempDist::new("broken");
        broken.write("app.json", r#"{ "pages": ["pages/index/index"] }"#);
        broken.write("pages/index/index.wxml", "<view><text></view>");
        let report = check_dist(&broken.path).unwrap();
        assert!(!report.ok);
        assert!(report.diagnostics.iter().any(|d| d.file == "pages/index/index.js" && d.level == "error"));
        assert!(report.diagnostics.iter().any(|d| d.file == "pages/index/index.wxml" && d.level == "error"));
    }
}
