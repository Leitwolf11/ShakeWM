// SPDX-FileCopyrightText: 2026 ShakeWM's Contributors
// SPDX-License-Identifier: BSD-2-Clause OR ISC

//! Criterion benchmarks for `shakewm-layout`.
#![allow(missing_docs)]

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use shakewm_layout::{LayoutEngine, LayoutParams};
use shakewm_protocol::LayoutKind;

fn bench_layouts(c: &mut Criterion) {
    let windows: Vec<u32> = (1..=32).collect();
    let params = LayoutParams::default();
    let mut engine = LayoutEngine::new();

    c.bench_function("master_stack_32_windows", |b| {
        b.iter(|| {
            black_box(engine.arrange(
                black_box(&LayoutKind::MasterStack),
                black_box(&windows),
                black_box(params),
                None,
            ))
        });
    });

    c.bench_function("dwindle_32_windows", |b| {
        b.iter(|| {
            black_box(engine.arrange(
                black_box(&LayoutKind::Dwindle),
                black_box(&windows),
                black_box(params),
                None,
            ))
        });
    });
}

criterion_group!(benches, bench_layouts);
criterion_main!(benches);
