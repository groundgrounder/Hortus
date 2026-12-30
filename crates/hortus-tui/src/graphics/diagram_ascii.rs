// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Frameless Unicode/ASCII diagram fallback for terminals without graphics support.

use hortus_diagram::{Diagram, Graph, Tree, parse_diagram_at};
use std::collections::{HashMap, HashSet};

pub fn render_mermaid_ascii(source: &str) -> Result<Vec<String>, String> {
    let body = strip_yaml_frontmatter(source);
    let diagram = parse_diagram_at(body, 0).map_err(|e| e.to_string())?;
    Ok(match diagram {
        Diagram::Tree(tree) => {
            let mut lines = Vec::new();
            let mut visited = HashSet::new();
            render_tree_node(&tree, tree.root, "", true, true, &mut visited, &mut lines);
            lines
        }
        Diagram::Graph(graph) => render_graph_ascii(&graph),
        other => render_fallback_lines(body, diagram_label(&other)),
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
    prefix: &str,
    is_root: bool,
    is_last: bool,
    visited: &mut HashSet<usize>,
    out: &mut Vec<String>,
) {
    if !visited.insert(node_idx) {
        return;
    }
    let Some(node) = tree.nodes.get(node_idx) else {
        return;
    };
    if is_root {
        out.push(node.label.clone());
    } else {
        let branch = if is_last { "└── " } else { "├── " };
        out.push(format!("{prefix}{branch}{}", node.label));
    }
    let next_prefix = if is_root {
        String::new()
    } else if is_last {
        format!("{prefix}    ")
    } else {
        format!("{prefix}│   ")
    };
    for (idx, &child_idx) in node.children.iter().enumerate() {
        let last = idx + 1 == node.children.len();
        render_tree_node(tree, child_idx, &next_prefix, false, last, visited, out);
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
                    chain.push(format!("── {elbl} ──> {lbl}"));
                } else {
                    chain.push(format!("──> {lbl}"));
                }
                visited.insert(cur.0);
                if let Some(ns) = children.get(&cur.0) {
                    if ns.len() == 1 && !visited.contains(&ns[0].0) {
                        cur = ns[0];
                        continue;
                    }
                    lines.push(chain.join(" "));
                    chain.clear();
                    render_graph_branches(ns, graph, &children, &mut visited, "  ", &mut lines);
                }
                break;
            }
            if !chain.is_empty() {
                lines.push(chain.join(" "));
            }
        } else {
            lines.push(root_label.to_owned());
            visited.insert(root);
            render_graph_branches(&outs, graph, &children, &mut visited, "", &mut lines);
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
    prefix: &str,
    lines: &mut Vec<String>,
) {
    for (idx, &(to, edge_label)) in outs.iter().enumerate() {
        let is_last = idx + 1 == outs.len();
        let branch = if is_last {
            "└──> "
        } else {
            "├──> "
        };
        let lbl = graph.nodes.get(to).map(|n| n.label.as_str()).unwrap_or("?");
        if let Some(elbl) = edge_label.filter(|s| !s.is_empty()) {
            lines.push(format!("{prefix}{branch}[{elbl}] {lbl}"));
        } else {
            lines.push(format!("{prefix}{branch}{lbl}"));
        }
        if visited.insert(to)
            && let Some(nexts) = children.get(&to)
        {
            let next_prefix = if is_last {
                format!("{prefix}     ")
            } else {
                format!("{prefix}│    ")
            };
            render_graph_branches(nexts, graph, children, visited, &next_prefix, lines);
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

fn diagram_label(diagram: &Diagram) -> &'static str {
    match diagram {
        Diagram::Tree(_) => "mindmap",
        Diagram::Graph(_) => "flowchart",
        Diagram::Sequence(_) => "sequence",
        Diagram::State(_) => "state",
        Diagram::Class(_) => "class",
        Diagram::Er(_) => "er",
        Diagram::Pie(_) => "pie",
        Diagram::Timeline(_) => "timeline",
        Diagram::Quadrant(_) => "quadrant",
        Diagram::Gantt(_) => "gantt",
        Diagram::GitGraph(_) => "gitgraph",
        Diagram::XyChart(_) => "xychart",
        Diagram::Journey(_) => "journey",
        Diagram::Kanban(_) => "kanban",
        Diagram::Radar(_) => "radar",
        Diagram::Sankey(_) => "sankey",
        Diagram::Treemap(_) => "treemap",
        Diagram::Packet(_) => "packet",
        Diagram::Block(_) => "block",
        Diagram::Requirement(_) => "requirement",
        Diagram::Architecture(_) => "architecture",
        Diagram::C4(_) => "c4",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_flowchart_and_mindmap_without_escape_sequences() {
        let flow = render_mermaid_ascii("flowchart LR\n  A[Start] --> B[Mid]\n  B --> C[End]")
            .expect("flowchart ascii");
        let joined = flow.join("\n");
        assert!(joined.contains("Start") && joined.contains("──>") && joined.contains("End"));
        assert!(!joined.contains('\x1b'));

        let mind =
            render_mermaid_ascii("mindmap\n  Root\n    One\n    Two").expect("mindmap ascii");
        let joined = mind.join("\n");
        assert!(
            joined.contains("Root") && joined.contains("├── One") && joined.contains("└── Two")
        );
        assert!(!joined.contains('\x1b'));
    }
}
