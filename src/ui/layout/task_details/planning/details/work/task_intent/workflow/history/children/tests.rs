use super::*;
use std::{collections::BTreeMap, time::Instant};
mod replay;

fn id(index: usize) -> String {
    uuid::Uuid::from_u128(index as u128 + 1).to_string()
}

fn members(count: usize) -> BTreeMap<String, GroupMember> {
    (0..count)
        .map(|i| {
            let uid = id(i);
            // Ten lanes in reverse lexical order stress dependency resolution.
            let dependencies = (i + 10 < count).then(|| id(i + 10)).into_iter().collect();
            (
                uid.clone(),
                GroupMember {
                    planning_uid: id(count + i),
                    title: uid,
                    parent: None,
                    dependencies,
                },
            )
        })
        .collect()
}

#[test]
fn expansion_lays_out_reversed_dependencies_and_subtasks_once() {
    let mut input = members(1000);
    input.get_mut(&id(999)).unwrap().parent = Some(id(989));
    let diagram = Diagram::new(input).unwrap();
    assert_eq!(diagram.rects.len(), 1000);
    assert_eq!(diagram.edges.len(), 990);
    for &(from, to) in &diagram.edges {
        assert!(diagram.rects[from].right() < diagram.rects[to].left());
    }
    let mut cyclic = members(50);
    cyclic.get_mut(&id(40)).unwrap().dependencies.push(id(0));
    assert!(Diagram::new(cyclic).is_err());
    let mut missing = members(1);
    missing
        .get_mut(&id(0))
        .unwrap()
        .dependencies
        .push("missing".into());
    assert!(Diagram::new(missing).is_err());
}

/// Measures the production egui child canvas through layout, clipping and tessellation.
/// Unit geometry tests cannot measure frame work. Uses a memory-only synthetic group,
/// built-in fonts and CPU tessellation. No display server, GPU, Docker or provider required.
#[test]
#[ignore = "manual rendering benchmark; times depend on host load and build profile"]
fn workflow_group_frame_benchmark() {
    for count in [50, 200, 1_000] {
        let view = replay::measure(count);
        let input = members(count);
        let start = Instant::now();
        let diagram = Diagram::new(input).unwrap();
        let layout = start.elapsed();
        for expanded in [false, true] {
            let ctx = egui::Context::default();
            let mut samples = Vec::new();
            for iteration in 0..105 {
                let start = Instant::now();
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(900., 500.),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CollapsingHeader::new("Implementation tasks")
                            .default_open(expanded)
                            .show(ui, |ui| {
                                draw(ui, egui::Id::new("group"), &diagram, |uid| {
                                    let key = (
                                        replay::GROUP.to_owned(),
                                        uuid::Uuid::parse_str(uid).unwrap(),
                                    );
                                    Some(&view.child_attempts.get(&key)?.state)
                                })
                            });
                    },
                );
                output.textures_delta.clear();
                std::hint::black_box(ctx.tessellate(output.shapes, output.pixels_per_point));
                if iteration >= 5 {
                    samples.push(start.elapsed());
                }
            }
            samples.sort_unstable();
            #[cfg(target_os = "linux")]
            {
                let status = std::fs::read_to_string("/proc/self/status").unwrap();
                let rss = status
                    .lines()
                    .find(|line| line.starts_with("VmRSS:"))
                    .unwrap();
                eprintln!("nodes={count} expanded={expanded} process {rss}");
            }
            eprintln!(
                "nodes={count} expanded={expanded} layout_us={} frame_p50_us={} frame_p95_us={}",
                layout.as_micros(),
                samples[49].as_micros(),
                samples[94].as_micros()
            );
        }
    }
}
