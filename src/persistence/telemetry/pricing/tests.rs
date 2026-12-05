use super::*;

fn metered(input: InputRates) -> Billing {
    Billing::Metered {
        input,
        output: 3_000_000,
    }
}

#[test]
fn tariffs_preserve_unknowns_and_do_not_double_charge_reasoning_or_cache() {
    let inclusive = metered(InputRates::Inclusive {
        regular: 2_000_000,
        cache_read: 500_000,
        cache_write: 4_000_000,
    });
    let separate = metered(InputRates::Separate {
        regular: 2_000_000,
        cache_read: 500_000,
        cache_write: 4_000_000,
    });
    let mut call = ModelCallUsage {
        input_tokens: Some(10),
        output_tokens: Some(4),
        reasoning_tokens: Some(3),
        cache_read_tokens: Some(4),
        cache_write_tokens: Some(2),
        ..Default::default()
    };
    assert_eq!(inclusive.estimate(&call), Some(30));
    assert_eq!(separate.estimate(&call), Some(42));
    call.cache_write_tokens = Some(8);
    assert_eq!(inclusive.estimate(&call), None);
    call.cache_write_tokens = None;
    assert_eq!(inclusive.estimate(&call), None);
    assert_eq!(separate.estimate(&call), None);
    let same_write = metered(InputRates::Inclusive {
        regular: 2_000_000,
        cache_read: 500_000,
        cache_write: 2_000_000,
    });
    assert_eq!(same_write.estimate(&call), Some(26));
    let flat = metered(InputRates::Combined { rate: 2_000_000 });
    assert_eq!(flat.estimate(&call), Some(32));
    assert_eq!(flat.estimate(&ModelCallUsage::default()), None);
    assert_eq!(Billing::Local.estimate(&ModelCallUsage::default()), Some(0));
    assert_eq!(
        Billing::Subscription.estimate(&ModelCallUsage::default()),
        Some(0)
    );
    let max = metered(InputRates::Combined { rate: u64::MAX });
    call.input_tokens = Some(u64::MAX);
    assert_eq!(max.estimate(&call), None);
}

/// The private settings writer and invocation snapshot must agree on a version even if a
/// second editor saves new prices. An arithmetic unit test cannot establish this recovery
/// boundary. Uses one temporary settings directory, with no external process or network.
#[test]
fn saved_price_survives_schedule_replacement_and_stale_editor_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    crate::persistence::harness_settings::with_settings_path(
        dir.path().join("harness-settings.json"),
        || {
            let empty = load().unwrap();
            let price = ModelPrice {
                harness: "fixture".into(),
                provider: "provider".into(),
                model: "pinned".into(),
                billing: metered(InputRates::Combined { rate: 1_000_000 }),
            };
            let schedule = Schedule {
                version: 1,
                models: vec![price.clone()],
            };
            replace(&empty.revision(), &schedule).unwrap();
            let captured = CapturedSchedule::load();
            let call = ModelCallUsage {
                provider: Some("provider".into()),
                requested_model: Some("pinned".into()),
                input_tokens: Some(3),
                output_tokens: Some(1),
                ..Default::default()
            };
            assert!(captured.quote("fixture", None, &call).is_none());
            let quote = captured.quote("fixture", Some("pinned"), &call).unwrap();
            assert_eq!(quote.usd_micros, Some(6));
            assert_eq!(quote.revision, schedule.revision());
            let changed = Schedule {
                version: 1,
                models: vec![ModelPrice {
                    billing: Billing::Subscription,
                    ..price
                }],
            };
            assert!(replace(&empty.revision(), &changed).is_err());
            replace(&schedule.revision(), &changed).unwrap();
            assert_eq!(
                captured.quote("fixture", Some("pinned"), &call),
                Some(quote)
            );
            assert_eq!(
                CapturedSchedule::load()
                    .quote("fixture", Some("pinned"), &call)
                    .unwrap()
                    .usd_micros,
                Some(0)
            );
            let reported = ModelCallUsage {
                model: Some("other".into()),
                ..call
            };
            assert!(
                captured
                    .quote("fixture", Some("pinned"), &reported)
                    .is_none()
            );
        },
    );
}
