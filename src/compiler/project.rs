use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

use super::{
    ComponentEntry, Diagnostic, PageEntry, ProjectSummary, TabBarConfig, TabBarItem, WindowConfig,
};

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RawWindowConfig {
    navigation_bar_title_text: Option<String>,
    navigation_bar_background_color: Option<String>,
    navigation_bar_text_style: Option<String>,
    background_color: Option<String>,
    enable_pull_down_refresh: Option<bool>,
    navigation_style: Option<String>,
}

impl RawWindowConfig {
    fn into_window_config(self) -> WindowConfig {
        WindowConfig {
            navigation_bar_title_text: self.navigation_bar_title_text,
            navigation_bar_background_color: self.navigation_bar_background_color,
            navigation_bar_text_style: self.navigation_bar_text_style,
            background_color: self.background_color,
            enable_pull_down_refresh: self.enable_pull_down_refresh,
            navigation_style: self.navigation_style,
        }
    }

    fn merge_over(&self, base: &WindowConfig) -> WindowConfig {
        WindowConfig {
            navigation_bar_title_text: self
                .navigation_bar_title_text
                .clone()
                .or_else(|| base.navigation_bar_title_text.clone()),
            navigation_bar_background_color: self
                .navigation_bar_background_color
                .clone()
                .or_else(|| base.navigation_bar_background_color.clone()),
            navigation_bar_text_style: self
                .navigation_bar_text_style
                .clone()
                .or_else(|| base.navigation_bar_text_style.clone()),
            background_color: self
                .background_color
                .clone()
                .or_else(|| base.background_color.clone()),
            enable_pull_down_refresh: self
                .enable_pull_down_refresh
                .or(base.enable_pull_down_refresh),
            navigation_style: self
                .navigation_style
                .clone()
                .or_else(|| base.navigation_style.clone()),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RawTabBarItem {
    page_path: String,
    text: String,
    icon_path: Option<String>,
    selected_icon_path: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RawTabBarConfig {
    color: Option<String>,
    selected_color: Option<String>,
    background_color: Option<String>,
    list: Vec<RawTabBarItem>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RawSubPackage {
    root: String,
    pages: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RawAppJson {
    pages: Vec<String>,
    #[serde(alias = "subpackages")]
    sub_packages: Vec<RawSubPackage>,
    entry_page_path: Option<String>,
    window: Option<RawWindowConfig>,
    tab_bar: Option<RawTabBarConfig>,
    using_components: BTreeMap<String, String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct RawPageOrComponentJson {
    using_components: BTreeMap<String, String>,
    style_isolation: Option<String>,
    #[serde(flatten)]
    window: RawWindowConfig,
}

pub fn normalize_rel_path(path: &str) -> String {
    let replaced = path.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for seg in replaced.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

pub fn resolve_rel_path(from_file: &str, target: &str) -> String {
    let target_norm = target.replace('\\', "/");
    if let Some(stripped) = target_norm.strip_prefix('/') {
        return normalize_rel_path(stripped);
    }
    let from_norm = normalize_rel_path(from_file);
    let base_dir = match from_norm.rsplit_once('/') {
        Some((dir, _)) => dir,
        None => "",
    };
    if base_dir.is_empty() {
        normalize_rel_path(&target_norm)
    } else {
        normalize_rel_path(&format!("{}/{}", base_dir, target_norm))
    }
}

fn resolve_component_target(dist_dir: &Path, from_json: &str, raw_target: &str) -> Option<String> {
    let trimmed = raw_target.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("plugin://")
        || trimmed.starts_with("plugin-private://")
        || trimmed.starts_with("dynamicLib://")
    {
        return None;
    }
    let resolved = resolve_rel_path(from_json, trimmed);
    if resolved.is_empty() {
        return None;
    }
    let has_direct = dist_dir.join(format!("{}.wxml", resolved)).is_file()
        || dist_dir.join(format!("{}.json", resolved)).is_file()
        || dist_dir.join(format!("{}.js", resolved)).is_file();
    if has_direct {
        return Some(resolved);
    }
    let index_candidate = format!("{}/index", resolved);
    let has_index = dist_dir.join(format!("{}.wxml", index_candidate)).is_file()
        || dist_dir.join(format!("{}.json", index_candidate)).is_file()
        || dist_dir.join(format!("{}.js", index_candidate)).is_file();
    if has_index {
        return Some(index_candidate);
    }
    Some(resolved)
}

fn scan_dist_files(
    dist_dir: &Path,
) -> Result<(Vec<String>, Vec<String>, usize, u64)> {
    let mut js_files = Vec::new();
    let mut wxs_files = Vec::new();
    let mut total_files = 0usize;
    let mut total_bytes = 0u64;

    fn walk(
        root: &Path,
        cur: &Path,
        js_files: &mut Vec<String>,
        wxs_files: &mut Vec<String>,
        total_files: &mut usize,
        total_bytes: &mut u64,
    ) -> Result<()> {
        let mut entries: Vec<PathBuf> = fs::read_dir(cur)
            .with_context(|| format!("Failed to read directory {}", cur.display()))?
            .filter_map(|e| e.ok().map(|ent| ent.path()))
            .collect();
        entries.sort();

        for path in entries {
            let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if file_name.starts_with('.') {
                continue;
            }
            let meta = fs::symlink_metadata(&path)?;
            if meta.is_dir() {
                walk(root, &path, js_files, wxs_files, total_files, total_bytes)?;
            } else if meta.is_file() {
                *total_files += 1;
                *total_bytes += meta.len();
                if let Ok(rel) = path.strip_prefix(root) {
                    let rel_str = rel.to_string_lossy().replace('\\', "/");
                    if rel_str.ends_with(".js") {
                        js_files.push(rel_str);
                    } else if rel_str.ends_with(".wxs") {
                        wxs_files.push(rel_str);
                    }
                }
            }
        }
        Ok(())
    }

    walk(
        dist_dir,
        dist_dir,
        &mut js_files,
        &mut wxs_files,
        &mut total_files,
        &mut total_bytes,
    )?;

    js_files.sort();
    wxs_files.sort();
    Ok((js_files, wxs_files, total_files, total_bytes))
}

pub fn inspect_project(dist_dir: &Path) -> Result<(ProjectSummary, Vec<Diagnostic>)> {
    let mut diagnostics = Vec::new();
    let summary = inspect_project_collecting(dist_dir, &mut diagnostics)?;
    Ok((summary, diagnostics))
}

pub fn inspect_project_collecting(
    dist_dir: &Path,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<ProjectSummary> {
    if !dist_dir.is_dir() {
        let msg = format!("Dist directory does not exist: {}", dist_dir.display());
        diagnostics.push(Diagnostic::error("app.json", 1, 1, msg.clone()));
        anyhow::bail!(msg);
    }

    let dist_root = fs::canonicalize(dist_dir)
        .unwrap_or_else(|_| dist_dir.to_path_buf())
        .to_string_lossy()
        .to_string();

    let app_json_path = dist_dir.join("app.json");
    if !app_json_path.is_file() {
        let msg = format!("Missing app.json in {}", dist_dir.display());
        diagnostics.push(Diagnostic::error("app.json", 1, 1, msg.clone()));
        anyhow::bail!(msg);
    }

    let app_json_str = fs::read_to_string(&app_json_path)
        .with_context(|| format!("Failed to read {}", app_json_path.display()))?;
    let raw_app: RawAppJson = match serde_json::from_str(&app_json_str) {
        Ok(v) => v,
        Err(err) => {
            let msg = format!("Invalid app.json: {}", err);
            diagnostics.push(Diagnostic::error(
                "app.json",
                err.line() as u32,
                err.column() as u32,
                msg.clone(),
            ));
            anyhow::bail!(msg);
        }
    };

    let global_window = raw_app
        .window
        .map(|w| w.into_window_config())
        .unwrap_or_default();

    let tab_bar = raw_app.tab_bar.map(|tb| TabBarConfig {
        color: tb.color,
        selected_color: tb.selected_color,
        background_color: tb.background_color,
        list: tb
            .list
            .into_iter()
            .map(|item| TabBarItem {
                page_path: normalize_rel_path(&item.page_path),
                text: item.text,
                icon_path: item.icon_path.map(|p| resolve_rel_path("app.json", &p)),
                selected_icon_path: item
                    .selected_icon_path
                    .map(|p| resolve_rel_path("app.json", &p)),
            })
            .collect(),
    });

    // Global usingComponents declared in app.json
    let mut global_using: BTreeMap<String, String> = BTreeMap::new();
    for (alias, raw_target) in &raw_app.using_components {
        if let Some(resolved) = resolve_component_target(dist_dir, "app.json", raw_target) {
            global_using.insert(alias.clone(), resolved);
        }
    }

    let mut pages = Vec::new();
    let mut seen_routes = BTreeSet::new();
    let mut component_queue: VecDeque<String> = VecDeque::new();
    let mut queued_components: BTreeSet<String> = BTreeSet::new();

    for comp_path in global_using.values() {
        if queued_components.insert(comp_path.clone()) {
            component_queue.push_back(comp_path.clone());
        }
    }

    // Main package pages
    for raw_route in &raw_app.pages {
        let route = normalize_rel_path(raw_route);
        if route.is_empty() || !seen_routes.insert(route.clone()) {
            continue;
        }
        let page_entry = load_page_entry(
            dist_dir,
            &route,
            "",
            &global_window,
            &global_using,
            diagnostics,
        );
        for comp_path in page_entry.using_components.values() {
            if queued_components.insert(comp_path.clone()) {
                component_queue.push_back(comp_path.clone());
            }
        }
        pages.push(page_entry);
    }

    // Subpackage pages
    let mut subpackages = Vec::new();
    for sub in &raw_app.sub_packages {
        let pkg_root = normalize_rel_path(&sub.root);
        if !pkg_root.is_empty() && !subpackages.contains(&pkg_root) {
            subpackages.push(pkg_root.clone());
        }
        for sub_page in &sub.pages {
            let sub_page_norm = normalize_rel_path(sub_page);
            let route = if pkg_root.is_empty() {
                sub_page_norm
            } else if sub_page_norm.is_empty() {
                pkg_root.clone()
            } else {
                format!("{}/{}", pkg_root, sub_page_norm)
            };
            if route.is_empty() || !seen_routes.insert(route.clone()) {
                continue;
            }
            let page_entry = load_page_entry(
                dist_dir,
                &route,
                &pkg_root,
                &global_window,
                &global_using,
                diagnostics,
            );
            for comp_path in page_entry.using_components.values() {
                if queued_components.insert(comp_path.clone()) {
                    component_queue.push_back(comp_path.clone());
                }
            }
            pages.push(page_entry);
        }
    }

    if pages.is_empty() {
        diagnostics.push(Diagnostic::error(
            "app.json",
            1,
            1,
            "No pages declared in app.json",
        ));
    }

    // Recursive component discovery
    let mut components = BTreeMap::new();
    while let Some(comp_path) = component_queue.pop_front() {
        if components.contains_key(&comp_path) {
            continue;
        }
        let comp_entry = load_component_entry(dist_dir, &comp_path, &global_using, diagnostics);
        for dep_path in comp_entry.using_components.values() {
            if queued_components.insert(dep_path.clone()) {
                component_queue.push_back(dep_path.clone());
            }
        }
        components.insert(comp_path, comp_entry);
    }

    let entry_page_path = raw_app
        .entry_page_path
        .map(|p| normalize_rel_path(&p))
        .filter(|p| !p.is_empty())
        .or_else(|| pages.first().map(|p| p.route.clone()))
        .unwrap_or_default();

    let (js_files, wxs_files, total_files, total_bytes) = scan_dist_files(dist_dir)?;

    let summary = ProjectSummary {
        dist_root,
        entry_page_path,
        pages,
        components,
        subpackages,
        tab_bar,
        global_window,
        js_files,
        wxs_files,
        total_files,
        total_bytes,
    };

    Ok(summary)
}

fn load_page_entry(
    dist_dir: &Path,
    route: &str,
    package_root: &str,
    global_window: &WindowConfig,
    global_using: &BTreeMap<String, String>,
    diagnostics: &mut Vec<Diagnostic>,
) -> PageEntry {
    let json_rel = format!("{}.json", route);
    let json_path = dist_dir.join(&json_rel);
    let mut using_components = global_using.clone();
    let mut window = global_window.clone();

    if json_path.is_file() {
        match fs::read_to_string(&json_path)
            .ok()
            .map(|s| serde_json::from_str::<RawPageOrComponentJson>(&s))
        {
            Some(Ok(raw)) => {
                window = raw.window.merge_over(global_window);
                for (alias, raw_target) in &raw.using_components {
                    if let Some(resolved) = resolve_component_target(dist_dir, &json_rel, raw_target)
                    {
                        using_components.insert(alias.clone(), resolved);
                    }
                }
            }
            Some(Err(err)) => {
                diagnostics.push(Diagnostic::error(
                    &json_rel,
                    err.line() as u32,
                    err.column() as u32,
                    format!("Invalid JSON in {}: {}", json_rel, err),
                ));
            }
            None => {}
        }
    }

    PageEntry {
        route: route.to_string(),
        package_root: package_root.to_string(),
        using_components,
        window,
    }
}

fn load_component_entry(
    dist_dir: &Path,
    comp_path: &str,
    global_using: &BTreeMap<String, String>,
    diagnostics: &mut Vec<Diagnostic>,
) -> ComponentEntry {
    let json_rel = format!("{}.json", comp_path);
    let json_path = dist_dir.join(&json_rel);
    let mut using_components = global_using.clone();
    let mut style_isolation = None;

    if json_path.is_file() {
        match fs::read_to_string(&json_path)
            .ok()
            .map(|s| serde_json::from_str::<RawPageOrComponentJson>(&s))
        {
            Some(Ok(raw)) => {
                style_isolation = raw.style_isolation;
                for (alias, raw_target) in &raw.using_components {
                    if let Some(resolved) = resolve_component_target(dist_dir, &json_rel, raw_target)
                    {
                        using_components.insert(alias.clone(), resolved);
                    }
                }
            }
            Some(Err(err)) => {
                diagnostics.push(Diagnostic::error(
                    &json_rel,
                    err.line() as u32,
                    err.column() as u32,
                    format!("Invalid JSON in {}: {}", json_rel, err),
                ));
            }
            None => {}
        }
    }

    ComponentEntry {
        path: comp_path.to_string(),
        using_components,
        style_isolation,
    }
}
