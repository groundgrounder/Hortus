// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Frameless box-free Unicode/ASCII diagram fallback for terminals without graphics support.

use crate::i18n::{Key, Lang, tr};
use hortus_diagram::{Diagram, Graph, Tree, parse_diagram_at};
use std::collections::{HashMap, HashSet};

pub fn render_mermaid_ascii(source: &str) -> Result<Vec<String>, String> {
    render_mermaid_ascii_localized(source, Lang::En)
}

pub fn render_mermaid_ascii_localized(source: &str, lang: Lang) -> Result<Vec<String>, String> {
    let body = strip_yaml_frontmatter(source);
    let diagram = parse_diagram_at(body, 0).map_err(|e| e.to_string())?;
    Ok(match diagram {
        Diagram::Tree(tree) => {
            let mut lines = Vec::new();
            let mut visited = HashSet::new();
            render_tree_node(&tree, tree.root, 0, &mut visited, &mut lines);
            lines
        }
        Diagram::Graph(graph) => render_graph_ascii(&graph),
        other => render_fallback_lines(body, tr(lang, diagram_label_key(&other))),
    })
}

fn strip_yaml_frontmatter(source: &str) -> &str {
    let rest = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut scan = 0usize;
    let first_non_empty = loop {
        if scan >= rest.len() {
            return rest;
        }
        let next = rest[scan..].find('\n').map_or(rest.len(), |r| scan + r + 1);
        let line = rest[scan..next].trim_end_matches(['\r', '\n']);
        if !line.trim().is_empty() {
            break (scan, next, line.trim());
        }
        scan = next;
    };
    if first_non_empty.2 != "---" {
        return rest;
    }
    scan = first_non_empty.1;
    while scan < rest.len() {
        let next = rest[scan..].find('\n').map_or(rest.len(), |r| scan + r + 1);
        let line = rest[scan..next].trim_end_matches(['\r', '\n']).trim();
        if line == "---" || line == "..." {
            return &rest[next..];
        }
        scan = next;
    }
    rest
}

fn render_tree_node(
    tree: &Tree,
    node_idx: usize,
    depth: usize,
    visited: &mut HashSet<usize>,
    out: &mut Vec<String>,
) {
    if !visited.insert(node_idx) {
        return;
    }
    let Some(node) = tree.nodes.get(node_idx) else {
        return;
    };
    if depth == 0 {
        out.push(node.label.clone());
    } else {
        let indent = "  ".repeat(depth);
        out.push(format!("{indent}↳ {}", node.label));
    }
    for &child_idx in &node.children {
        render_tree_node(tree, child_idx, depth + 1, visited, out);
    }
}

fn render_graph_ascii(graph: &Graph) -> Vec<String> {
    let mut children: HashMap<usize, Vec<(usize, Option<&str>)>> = HashMap::new();
    let mut incoming: HashSet<usize> = HashSet::new();
    for edge in &graph.edges {
        if !edge.visible {
            continue;
        }
        children
            .entry(edge.from)
            .or_default()
            .push((edge.to, edge.label.as_deref()));
        incoming.insert(edge.to);
    }
    let roots: Vec<usize> = (0..graph.nodes.len())
        .filter(|id| !incoming.contains(id))
        .collect();
    let mut lines = Vec::new();
    let mut visited = HashSet::new();
    let label = |idx: usize| -> &str {
        graph
            .nodes
            .get(idx)
            .map(|n| n.label.as_str())
            .unwrap_or("?")
    };
    let start_nodes = if roots.is_empty() && !graph.nodes.is_empty() {
        vec![0]
    } else {
        roots
    };
    for root in start_nodes {
        if visited.contains(&root) {
            continue;
        }
        let root_label = label(root);
        let outs = children.get(&root).cloned().unwrap_or_default();
        if outs.len() == 1 && !visited.contains(&outs[0].0) {
            let mut chain = vec![root_label.to_owned()];
            let mut cur = outs[0];
            visited.insert(root);
            while !visited.contains(&cur.0) {
                let lbl = label(cur.0);
                if let Some(elbl) = cur.1.filter(|s| !s.is_empty()) {
                    chain.push(format!("-- {elbl} -> {lbl}"));
                } else {
                    chain.push(format!("-> {lbl}"));
                }
                visited.insert(cur.0);
                if let Some(ns) = children.get(&cur.0) {
                    if ns.len() == 1 && !visited.contains(&ns[0].0) {
                        cur = ns[0];
                        continue;
                    }
                    lines.push(chain.join(" "));
                    chain.clear();
                    render_graph_branches(ns, graph, &children, &mut visited, 1, &mut lines);
                }
                break;
            }
            if !chain.is_empty() {
                lines.push(chain.join(" "));
            }
        } else {
            lines.push(root_label.to_owned());
            visited.insert(root);
            render_graph_branches(&outs, graph, &children, &mut visited, 1, &mut lines);
        }
    }
    for idx in 0..graph.nodes.len() {
        if visited.insert(idx) {
            lines.push(label(idx).to_owned());
        }
    }
    if lines.is_empty() {
        lines.push("∅".into());
    }
    lines
}

fn render_graph_branches(
    outs: &[(usize, Option<&str>)],
    graph: &Graph,
    children: &HashMap<usize, Vec<(usize, Option<&str>)>>,
    visited: &mut HashSet<usize>,
    depth: usize,
    lines: &mut Vec<String>,
) {
    let indent = "  ".repeat(depth);
    for &(to, edge_label) in outs {
        let lbl = graph.nodes.get(to).map(|n| n.label.as_str()).unwrap_or("?");
        if let Some(elbl) = edge_label.filter(|s| !s.is_empty()) {
            lines.push(format!("{indent}↳ [{elbl}] {lbl}"));
        } else {
            lines.push(format!("{indent}↳ {lbl}"));
        }
        if visited.insert(to)
            && let Some(nexts) = children.get(&to)
        {
            render_graph_branches(nexts, graph, children, visited, depth + 1, lines);
        }
    }
}

fn render_fallback_lines(source: &str, kind: &str) -> Vec<String> {
    let mut lines = vec![kind.to_owned()];
    for line in source.lines().skip(1).take(12) {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            lines.push(format!("  {trimmed}"));
        }
    }
    lines
}

fn diagram_label_key(diagram: &Diagram) -> Key {
    match diagram {
        Diagram::Tree(_) => Key::DiagramKindMindmap,
        Diagram::Graph(_) => Key::DiagramKindFlowchart,
        Diagram::Sequence(_) => Key::DiagramKindSequence,
        Diagram::State(_) => Key::DiagramKindState,
        Diagram::Class(_) => Key::DiagramKindClass,
        Diagram::Er(_) => Key::DiagramKindEr,
        Diagram::Pie(_) => Key::DiagramKindPie,
        Diagram::Timeline(_) => Key::DiagramKindTimeline,
        Diagram::Quadrant(_) => Key::DiagramKindQuadrant,
        Diagram::Gantt(_) => Key::DiagramKindGantt,
        Diagram::GitGraph(_) => Key::DiagramKindGitGraph,
        Diagram::XyChart(_) => Key::DiagramKindXyChart,
        Diagram::Journey(_) => Key::DiagramKindJourney,
        Diagram::Kanban(_) => Key::DiagramKindKanban,
        Diagram::Radar(_) => Key::DiagramKindRadar,
        Diagram::Sankey(_) => Key::DiagramKindSankey,
        Diagram::Treemap(_) => Key::DiagramKindTreemap,
        Diagram::Packet(_) => Key::DiagramKindPacket,
        Diagram::Block(_) => Key::DiagramKindBlock,
        Diagram::Requirement(_) => Key::DiagramKindRequirement,
        Diagram::Architecture(_) => Key::DiagramKindArchitecture,
        Diagram::C4(_) => Key::DiagramKindC4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_flowchart_and_mindmap_without_escape_or_box_chars() {
        let flow = render_mermaid_ascii("flowchart LR\n  A[Start] --> B[Mid]\n  B --> C[End]")
            .expect("flowchart ascii");
        let joined = flow.join("\n");
        assert!(joined.contains("Start") && joined.contains("->") && joined.contains("End"));
        assert!(!joined.contains('\x1b'));
        for ch in ['│', '┌', '┐', '└', '┘', '├', '┤', '┬', '┴', '┼'] {
            assert!(!joined.contains(ch), "unexpected box char {ch}");
        }

        let mind =
            render_mermaid_ascii("mindmap\n  Root\n    One\n    Two").expect("mindmap ascii");
        let joined = mind.join("\n");
        assert!(joined.contains("Root") && joined.contains("↳ One") && joined.contains("↳ Two"));
        assert!(!joined.contains('\x1b'));
        for ch in ['│', '┌', '┐', '└', '┘', '├', '┤', '┬', '┴', '┼'] {
            assert!(!joined.contains(ch), "unexpected box char {ch}");
        }
    }
}
