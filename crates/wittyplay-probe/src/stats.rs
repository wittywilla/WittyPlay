// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The few numbers every measurement is summed up with.

/// The middle value, or the upper of the two in the middle. Nothing is 0.
pub fn median(v: &[f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    s[s.len() / 2]
}

/// The mean, or 0 for nothing.
pub fn mean(v: &[f64]) -> f64 {
    if v.is_empty() { 0.0 } else { v.iter().sum::<f64>() / v.len() as f64 }
}

/// The largest, or 0 for nothing.
pub fn largest(v: &[f64]) -> f64 {
    v.iter().copied().fold(0.0, f64::max)
}

/// Formats a number as Go prints a float in a list or a map: no decimals when it has none.
pub fn go_num(n: f64) -> String {
    format!("{n}")
}

/// Formats numbers as Go prints a slice: `[1 2.5 3]`.
pub fn go_list(v: &[f64]) -> String {
    format!("[{}]", v.iter().map(|n| go_num(*n)).collect::<Vec<_>>().join(" "))
}

/// Formats a map as Go prints one, sorted by key: `map[dark:0 read:12]`.
pub fn go_map(m: &std::collections::BTreeMap<String, f64>) -> String {
    format!("map[{}]", m.iter().map(|(k, v)| format!("{k}:{}", go_num(*v))).collect::<Vec<_>>().join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn the_middle_of_a_list_is_the_upper_middle() {
        assert_eq!(median(&[]), 0.0);
        assert_eq!(median(&[5.0]), 5.0);
        assert_eq!(median(&[9.0, 1.0, 5.0]), 5.0);
        assert_eq!(median(&[4.0, 1.0, 3.0, 2.0]), 3.0);
    }

    #[test]
    fn means_and_largest_of_nothing_are_zero() {
        assert_eq!(mean(&[]), 0.0);
        assert_eq!(mean(&[1.0, 2.0, 6.0]), 3.0);
        assert_eq!(largest(&[]), 0.0);
        assert_eq!(largest(&[1.0, 7.5, 3.0]), 7.5);
    }

    #[test]
    fn lists_and_maps_print_as_go_does() {
        assert_eq!(go_list(&[1.0, 2.5, 3.0]), "[1 2.5 3]");
        assert_eq!(go_list(&[]), "[]");
        let mut m = BTreeMap::new();
        m.insert("read".to_string(), 12.0);
        m.insert("dark".to_string(), 0.0);
        assert_eq!(go_map(&m), "map[dark:0 read:12]");
    }
}
