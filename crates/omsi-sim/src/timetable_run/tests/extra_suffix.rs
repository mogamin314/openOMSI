//! The extra IBIS suffixes 71-96 (a letter before the line number) of the Nissan Diesel 96MC II's
//! matrix: typed for a line like "P5" only for a bus whose constfile switches them on.

use super::*;

const IBIS_VARS: &str = "IBIS_LinieKurs\nIBIS_Linie_Suffix\nIBIS_Linie_Complex\nIBIS_TerminusIndex\nIBIS_TerminusCode\nIBIS_RouteIndex\n";

fn bus(consts: &str) -> crate::VehicleInstance {
    script_test_vehicle_with_consts("{frame}\n{end}\n", IBIS_VARS, "IBIS_terminus_name\n", consts)
}

/// A made-up London depot file: P5 and P13 (route codes 501 and 1301, no plain 5 or 13), the
/// night line N2 and the express X68, all to one terminus each.
fn london_depot() -> omsi_vehicle::Hof {
    let terminus = |code: i32, id: &str| omsi_vehicle::hof::Terminus {
        code,
        texture_id: id.into(),
        strings: vec![id.into()],
        ..Default::default()
    };
    let trip = |code: &str, route: &str, line: &str| omsi_vehicle::hof::InfoTrip {
        code: code.into(),
        route: route.into(),
        line: line.into(),
        ..Default::default()
    };
    omsi_vehicle::Hof {
        termini: vec![terminus(10, "Orpington"), terminus(11, "Crystal Palace"), terminus(12, "Brixton"), terminus(13, "Waterloo")],
        info_trips: vec![trip("501", "10", "P5"), trip("1301", "11", "P13"), trip("302", "12", "N2"), trip("6801", "13", "X68")],
        info_busstop_lists: vec![vec![], vec![], vec![], vec![]],
        ..Default::default()
    }
}

#[test]
fn the_extra_suffix_is_the_letters_place_in_the_alphabet_from_70() {
    assert_eq!(extra_letter_suffix("P5"), Some(86));
    assert_eq!(extra_letter_suffix("P13"), Some(86));
    assert_eq!(extra_letter_suffix("p13"), Some(86));
    assert_eq!(extra_letter_suffix("F1"), Some(76));
    assert_eq!(extra_letter_suffix("W1"), Some(93));
    assert_eq!(extra_letter_suffix("Z9"), Some(96));
    // the stock codes of N and X (and the other letters the matrices know) stay as they are
    for line in ["N2", "X68", "E5", "S5", "A5", "D5", "C5", "B5", "U5", "M41"] {
        assert_eq!(extra_letter_suffix(line), None, "{line}");
    }
    // a letter after the number would be drawn in front of it; no digits, no line
    for line in ["5P", "5E", "5", "P", "", "TML"] {
        assert_eq!(extra_letter_suffix(line), None, "{line}");
    }
    // the stock mapping itself does not change
    assert_eq!(line_suffix_from_text("P5"), 0);
    assert_eq!(line_suffix_from_text("N2"), 35);
    assert_eq!(line_suffix_from_text("X68"), 36);
}

#[test]
fn only_a_bus_with_the_constfile_switch_uses_the_extra_suffixes() {
    assert!(uses_extra_ibis_suffixes(&bus("[const]\nMatrix_UseExtraIBISSuffixes\n1\n")));
    assert!(!uses_extra_ibis_suffixes(&bus("[const]\nMatrix_UseExtraIBISSuffixes\n0\n")));
    assert!(!uses_extra_ibis_suffixes(&bus("[const]\nMatrix_IBISNrMode\n1\n")));
    assert!(!uses_extra_ibis_suffixes(&bus("")));
}

#[test]
fn a_duty_types_the_letter_suffix_only_for_a_bus_that_draws_it() {
    let hof = london_depot();
    let typed = |line: &str, terminus: &str, extra: bool| {
        let t = ibis_target_for(&hof, line, terminus, &[], None, extra).expect("a target");
        (t.line, t.suffix, t.route)
    };
    // the extra-suffix bus: P5 and P13 type 86, with their own line number and route
    assert_eq!(typed("P5", "Orpington", true), (5, 86, Some(1)));
    assert_eq!(typed("P13", "Crystal Palace", true), (13, 86, Some(1)));
    // every other bus keeps suffix 0 for them, and `ibis_target` is that
    assert_eq!(typed("P5", "Orpington", false), (5, 0, Some(1)));
    assert_eq!(typed("P13", "Crystal Palace", false), (13, 0, Some(1)));
    let plain = ibis_target(&hof, "P5", "Orpington", &[], None).expect("a target");
    assert_eq!((plain.line, plain.suffix), (5, 0));
    // N and X are the same on both
    for extra in [false, true] {
        assert_eq!(typed("N2", "Brixton", extra), (3, 35, Some(2)));
        assert_eq!(typed("X68", "Waterloo", extra), (68, 36, Some(1)));
    }
}

#[test]
fn the_player_and_ai_destination_gets_the_extra_suffix_on_such_a_bus_only() {
    let hof = london_depot();
    let extra = "[const]\nMatrix_UseExtraIBISSuffixes\n1\n";
    for (consts, p5, p13, n2) in [(extra, 86.0, 86.0, 35.0), ("", 0.0, 0.0, 35.0)] {
        let mut v = bus(consts);
        set_player_destination_directly(&mut v, Some(&hof), "P5", "Orpington", &[]);
        assert_eq!((v.var("IBIS_LinieKurs"), v.var("IBIS_Linie_Suffix")), (Some(5.0), Some(p5)), "{consts:?}");
        assert_eq!(v.var("IBIS_Linie_Complex"), Some(500.0 + p5));
        set_ai_destination(&mut v, Some(&hof), "P13", "Crystal Palace", &[]);
        assert_eq!((v.var("IBIS_LinieKurs"), v.var("IBIS_Linie_Suffix")), (Some(13.0), Some(p13)), "{consts:?}");
        assert_eq!(v.var("IBIS_Linie_Complex"), Some(1300.0 + p13));
        set_ai_destination(&mut v, Some(&hof), "N2", "Brixton", &[]);
        assert_eq!((v.var("IBIS_LinieKurs"), v.var("IBIS_Linie_Suffix")), (Some(3.0), Some(n2)), "{consts:?}");
        // a line number alone is no letter on either
        set_ai_destination(&mut v, Some(&hof), "P5", "Orpington", &[]);
        set_player_destination_directly(&mut v, Some(&hof), "5", "Orpington", &[]);
        assert_eq!(v.var("IBIS_Linie_Suffix"), Some(0.0), "{consts:?}");
    }
}
