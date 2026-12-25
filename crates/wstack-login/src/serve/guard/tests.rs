use std::net::{IpAddr, Ipv4Addr};

use super::*;

const START: u64 = 0;

fn client(origin: Origin, address: u32) -> Client {
    let address = IpAddr::V4(Ipv4Addr::from(address));
    Client { origin, address }
}
fn direct(address: u32) -> Client {
    client(Origin::Direct, address)
}
fn tunnel(address: u32) -> Client {
    client(Origin::Tunnel, address)
}
fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// A guard and its clock.
struct Test(Guard, Instant);

impl Test {
    fn new() -> Self {
        Self(Guard::default(), Instant::now())
    }
    fn mistake(&mut self, from: Client, name: &str, at: u64) {
        self.0.mistake(from, name, self.1 + secs(at));
    }
    fn rest(&self, from: Client, name: &str, at: u64) -> u64 {
        self.0.rest(from, name, self.1 + secs(at)).as_secs()
    }
}

#[test]
fn a_wait_doubles_from_the_third_mistake_to_a_minute() {
    let waits = [0, 1, 2, 3, 4, 5, 8, 9, 40, 100, u32::MAX].map(|n| wait(n).as_secs());
    assert_eq!(waits, [0, 0, 0, 1, 2, 4, 32, 60, 60, 60, 60]);
}

#[test]
fn a_wait_goes_by_and_the_next_one_is_longer() {
    let mut test = Test::new();
    for _ in 0..2 {
        test.mistake(direct(1), "a", START);
        assert_eq!(test.rest(direct(1), "a", START), 0);
    }
    test.mistake(direct(1), "a", START);
    let half = test.1 + Duration::from_millis(400);
    assert_eq!(
        test.0.rest(direct(1), "a", half),
        Duration::from_millis(600)
    );
    assert_eq!(test.rest(direct(1), "a", 1), 0);
    test.mistake(direct(1), "a", 1);
    assert_eq!(test.rest(direct(1), "a", 1), 2);
    // Not for somebody else, and not for another name.
    assert_eq!(test.rest(direct(2), "a", 1), 0);
    assert_eq!(test.rest(tunnel(1), "a", 1), 0);
    assert_eq!(test.rest(direct(1), "b", 1), 0);
    let now = test.1;
    test.0.right(direct(1), "b", now);
    assert_eq!(test.rest(direct(1), "a", 1), 2);
    test.0.right(direct(1), "a", now);
    assert_eq!(test.rest(direct(1), "a", 1), 0);
}

#[test]
fn a_row_ends_after_a_quarter_of_an_hour() {
    let mut test = Test::new();
    for _ in 0..5 {
        test.mistake(direct(1), "a", START);
    }
    test.mistake(direct(1), "a", 14 * 60);
    assert_eq!(test.rest(direct(1), "a", 14 * 60), 8);
    test.mistake(direct(1), "a", 29 * 60);
    assert_eq!(test.rest(direct(1), "a", 29 * 60), 0);
}

#[test]
fn trying_many_names_does_not_help() {
    let mut test = Test::new();
    for n in 0..19 {
        test.mistake(direct(1), &n.to_string(), START);
    }
    assert_eq!(test.rest(direct(1), "new", START), 0);
    test.mistake(direct(1), "19", 9 * 60);
    assert_eq!(test.rest(direct(1), "new", 9 * 60), 60);
    assert_eq!(test.rest(direct(1), "new", 9 * 60 + 10), 50);
    assert_eq!(test.rest(direct(2), "new", 9 * 60), 0);
    // Those of ten minutes ago count no more.
    test.mistake(direct(1), "20", 10 * 60);
    assert_eq!(test.rest(direct(1), "new", 10 * 60), 0);
}

#[test]
fn many_addresses_do_not_help_and_a_tunnel_does_not_slow_the_others() {
    let mut test = Test::new();
    for n in 0..30 {
        test.mistake(tunnel(n), "a", START);
    }
    assert_eq!(test.rest(tunnel(99), "a", START), 0);
    test.mistake(tunnel(30), "a", 59 * 60);
    assert_eq!(test.rest(tunnel(99), "a", 59 * 60), 5);
    assert_eq!(test.rest(tunnel(99), "a", 59 * 60 + 5), 0);
    assert_eq!(test.rest(direct(99), "a", 59 * 60), 0);
    test.mistake(tunnel(31), "a", 60 * 60);
    assert_eq!(test.rest(tunnel(99), "a", 60 * 60), 0);

    for n in 0..31 {
        test.mistake(direct(n), "a", START);
    }
    assert_eq!(test.rest(direct(99), "a", START), 5);
}

#[test]
fn who_logged_in_before_is_slowed_only_by_others_who_did() {
    let mut test = Test::new();
    let now = test.1;
    for n in 100..132 {
        test.0.right(direct(n), "a", now);
    }
    for n in 0..31 {
        test.mistake(direct(n), "a", START);
    }
    assert_eq!(test.rest(direct(99), "a", START), 5);
    assert_eq!(test.rest(direct(131), "a", START), 0);
    // Whoever has a PIN of their own does not get more tries at another one by that.
    for n in 100..131 {
        assert_eq!(test.rest(direct(131), "a", START), 0);
        test.mistake(direct(n), "b", START);
    }
    assert_eq!(test.rest(direct(131), "a", START), 5);
    assert_eq!(test.rest(tunnel(131), "a", START), 0);
}

#[test]
fn no_more_is_remembered_than_there_is_room_for() {
    let mut test = Test::new();
    let most = u32::try_from(REMEMBERED).unwrap();
    for n in 0..most {
        test.mistake(direct(n), "a", u64::from(n));
    }
    // One that is there already pushes nobody out.
    test.mistake(direct(0), "a", u64::from(most));
    assert_eq!(test.0.rows.len(), REMEMBERED);
    test.mistake(direct(most), "a", u64::from(most));
    for all in [test.0.rows.len(), test.0.each.len()] {
        assert_eq!(all, REMEMBERED);
    }
    for n in 0..=most {
        let now = test.1 + secs(u64::from(n));
        test.0.right(direct(n), "b", now);
    }
    assert_eq!(test.0.known.len(), REMEMBERED);
    assert!(!test.0.known.contains_key(&direct(0)));
    let there = |n| test.0.each.contains_key(&direct(n));
    assert!(there(0) && !there(1) && there(2) && there(most));
    assert_eq!(test.0.all[&(Origin::Direct, false)].0.len(), 31);
    for n in 0..50 {
        test.mistake(direct(0), &n.to_string(), START);
    }
    assert_eq!(test.0.each[&direct(0)].0.len(), 20);
}
