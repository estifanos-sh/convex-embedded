//! The scaling law's own laws: a path whose counted work grows as its dimension allows passes,
//! one that grows faster fails and names the dimension and the counter, and each run is the drawn
//! shape and then that shape with exactly one dimension multiplied.

use std::panic::{catch_unwind, AssertUnwindSafe};

use testkit::{Dimension, Scaling, Shape, Work};

fn settings() -> hegel::Settings {
    testkit::settings(12)
}

/// The message `run` panicked with, or `None` when it passed.
fn failure(run: impl FnOnce()) -> Option<String> {
    let payload = catch_unwind(AssertUnwindSafe(run)).err()?;
    let message = payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| {
            payload
                .downcast_ref::<&str>()
                .map(|text| (*text).to_owned())
        })
        .unwrap_or_default();
    Some(message)
}

fn counted(name: &'static str, value: u64) -> Work {
    Work::new().with(name, value)
}

#[test]
fn a_path_that_grows_as_its_dimension_allows_passes() {
    Scaling::new(&[Dimension::linear("rows", 1, 100)])
        .run(settings(), |shape| counted("work", 3 * shape.get("rows")));
    // An index lookup: a step a level of a binary tree over the rows.
    Scaling::new(&[Dimension::flat("rows", 100, 1_000)])
        .slack("work", 3)
        .run(settings(), |shape| {
            counted("work", u64::from((shape.get("rows") + 2).ilog2()))
        });
    Scaling::new(&[Dimension::constant("rows", 1, 100)]).run(settings(), |_| counted("work", 7));
}

#[test]
fn a_quadratic_path_fails_a_linear_law_naming_its_dimension_and_counter() {
    let message = failure(|| {
        Scaling::new(&[
            Dimension::constant("held", 1, 4),
            Dimension::linear("rows", 1, 100),
        ])
        .run(settings(), |shape| {
            let rows = shape.get("rows");
            counted("reads", rows * rows)
        });
    })
    .expect("a quadratic path breaks a linear law");
    assert!(
        message.contains("reads grew") && message.contains("when rows went"),
        "{message}"
    );
    assert!(message.contains("at held=1, rows="), "{message}");
}

#[test]
fn a_linear_path_fails_a_flat_law_and_a_logarithmic_one_a_constant_law() {
    assert!(failure(|| {
        Scaling::new(&[Dimension::flat("rows", 1, 100)])
            .run(settings(), |shape| counted("work", shape.get("rows")));
    })
    .is_some());
    assert!(failure(|| {
        Scaling::new(&[Dimension::constant("rows", 2, 100)]).run(settings(), |shape| {
            counted("work", u64::from(shape.get("rows").ilog2()))
        });
    })
    .is_some());
}

#[test]
fn slack_covers_a_fixed_amount_by_the_counter_s_name_or_its_last_word() {
    let grows = |shape: &Shape| {
        Work::new()
            .with("read bytes", 100 + shape.get("rows").min(2))
            .with("write bytes", 100)
    };
    let law = || Scaling::new(&[Dimension::constant("rows", 1, 1)]);
    assert!(failure(|| law().run(settings(), grows)).is_some());
    law().slack("bytes", 20).run(settings(), grows);
    assert!(failure(|| {
        law()
            .slack("bytes", 20)
            .slack("read bytes", 0)
            .run(settings(), grows);
    })
    .is_some());
}

#[test]
fn a_steady_counter_holds_level_whatever_dimension_grows() {
    let measure = |shape: &Shape| {
        Work::new()
            .with("total", shape.get("rows"))
            .with("per row", 4)
    };
    Scaling::new(&[Dimension::linear("rows", 1, 100)])
        .steady("row")
        .run(settings(), measure);
    assert!(failure(|| {
        Scaling::new(&[Dimension::linear("rows", 1, 100)])
            .steady("total")
            .run(settings(), measure);
    })
    .is_some());
}

#[test]
fn each_case_measures_the_drawn_shape_then_one_dimension_multiplied() {
    let mut shapes = Vec::new();
    Scaling::new(&[
        Dimension::linear("rows", 1, 9),
        Dimension::linear("width", 1, 9),
    ])
    .factor(16)
    .run(settings(), |shape| {
        shapes.push(shape.clone());
        counted("work", shape.get("rows") * shape.get("width"))
    });
    assert_ne!(shapes.len(), 0);
    for pair in shapes.chunks(2) {
        let [base, grown] = pair else {
            panic!("a case measures two shapes");
        };
        let multiplied: Vec<&str> = ["rows", "width"]
            .into_iter()
            .filter(|name| grown.get(name) != base.get(name))
            .collect();
        let [name] = multiplied[..] else {
            panic!("one dimension grows: {base} then {grown}");
        };
        assert_eq!(grown.get(name), 16 * base.get(name));
        assert!((1..=9).contains(&base.get(name)));
    }
}

#[test]
fn a_scaled_run_that_drops_a_counter_fails() {
    assert!(failure(|| {
        Scaling::new(&[Dimension::linear("rows", 1, 9)]).run(settings(), |shape| {
            if shape.get("rows") > 9 {
                Work::new()
            } else {
                counted("work", 1)
            }
        });
    })
    .is_some());
}

#[test]
fn a_counter_only_the_scaled_run_counts_grows_from_nothing() {
    let appears = |shape: &Shape| {
        let work = Work::new().with("calls", 3);
        if shape.get("rows") > 9 {
            work.with("scans", 1)
        } else {
            work
        }
    };
    assert!(failure(|| {
        Scaling::new(&[Dimension::linear("rows", 1, 9)]).run(settings(), appears);
    })
    .is_some());
    Scaling::new(&[Dimension::linear("rows", 1, 9)])
        .slack("scans", 1)
        .run(settings(), appears);
}

/// From one to ten, a flat dimension allows `log(12) / log(3)`, about 2.26 times, and a linear one
/// ten times that.
#[test]
fn a_dimension_allows_its_growth_times_the_logarithm_and_no_more() {
    let grows = |base: u64, scaled: u64| {
        move |shape: &Shape| counted("work", if shape.get("rows") > 1 { scaled } else { base })
    };
    let law = |dimension: Dimension| Scaling::new(&[dimension]);
    law(Dimension::flat("rows", 1, 1)).run(settings(), grows(100, 226));
    assert!(
        failure(|| law(Dimension::flat("rows", 1, 1)).run(settings(), grows(100, 227))).is_some()
    );
    law(Dimension::linear("rows", 1, 1)).run(settings(), grows(100, 2_261));
    assert!(
        failure(|| law(Dimension::linear("rows", 1, 1)).run(settings(), grows(100, 2_263)))
            .is_some()
    );
    law(Dimension::constant("rows", 1, 1)).run(settings(), grows(100, 100));
    assert!(
        failure(|| law(Dimension::constant("rows", 1, 1)).run(settings(), grows(100, 101)))
            .is_some()
    );
}
