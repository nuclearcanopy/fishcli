//! Who may take from which town's crop store.
//!
//! A membership is paid a week at a time at the store. A paid week gives
//! an allowance of units to take from whatever the store holds. The fee
//! for a week falls due when the week begins and the membership lapses
//! if the week ends unpaid. At most `MAX_MEMBERSHIPS` at once, and each
//! one past the third costs more: a farmer will feed three or four
//! households from away, and a fifth is a stretch for everybody.
//!
//! The ledger is the only farm state that is saved. A store's stock is
//! `life::deposited` less what the player took in the same window.

use super::life::{self, DAY, KEEP_DAYS};
use super::Farm;
use serde::{Deserialize, Serialize};

pub const MAX_MEMBERSHIPS: usize = 5;
/// Game days in a week.
pub const WEEK_DAYS: i64 = 7;
/// Fee multiplier for the first, second, ... fifth membership held.
pub const LEVY: [f32; MAX_MEMBERSHIPS] = [1.0, 1.0, 1.0, 1.35, 1.8];
/// Share of a week's harvest a member may take, percent.
const SHARE_PCT: u32 = 12;
/// Fee for the first three, as a share of what the allowance would sell
/// for, percent. Under a hundred so three towns pay back even sold; the
/// allowance is worth about three times its sale value as bait.
const FEE_PCT: u32 = 80;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Membership {
    /// The town's anchor.
    pub town: (i32, i32),
    pub name: String,
    /// Last week paid for.
    pub paid_through: i64,
    /// Week the allowance count is for.
    pub taken_week: i64,
    pub taken: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Take {
    pub town: (i32, i32),
    /// Game minute.
    pub at: u64,
    pub item: String,
    pub qty: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Ledger {
    #[serde(default)]
    pub members: Vec<Membership>,
    #[serde(default)]
    pub takes: Vec<Take>,
    /// Last week the due notices went out for.
    #[serde(default)]
    pub noticed_week: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refuse {
    /// Five memberships already.
    Full,
    /// Not enough valu: this is the fee.
    Broke(u64),
    NotMember,
    /// This week is not paid for.
    Unpaid,
    /// This week's allowance is used up.
    NoneLeft,
    /// The store has none of that.
    Empty,
    /// Paid up as far ahead as the store takes.
    AheadAlready,
}

pub fn week_of(minute: f64) -> i64 {
    (minute / DAY).floor() as i64 / WEEK_DAYS
}

/// Minutes left in the week `minute` falls in.
pub fn week_left(minute: f64) -> f64 {
    let w = week_of(minute);
    ((w + 1) * WEEK_DAYS) as f64 * DAY - minute
}

/// A town's terms: the base weekly fee and the weekly allowance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Terms {
    pub fee: u64,
    pub allowance: u32,
}

/// What the produce of a farm's climate sells for, on average, per unit.
fn mean_value(farm: &Farm) -> f64 {
    let v: Vec<u64> = crate::crops::CROPS.iter().filter(|c| c.climate & farm.climate != 0).map(|c| c.value).collect();
    if v.is_empty() {
        4.0
    } else {
        v.iter().sum::<u64>() as f64 / v.len() as f64
    }
}

pub fn terms(farm: &Farm) -> Terms {
    let allowance = (life::weekly_yield(farm) * SHARE_PCT / 100).clamp(10, 90);
    let worth = allowance as f64 * mean_value(farm);
    let fee = ((worth * FEE_PCT as f64 / 100.0 / 5.0).ceil() * 5.0) as u64;
    Terms { fee: fee.max(20), allowance }
}

impl Ledger {
    pub fn member(&self, town: (i32, i32)) -> Option<&Membership> {
        self.members.iter().find(|m| m.town == town)
    }

    fn member_mut(&mut self, town: (i32, i32)) -> Option<&mut Membership> {
        self.members.iter_mut().find(|m| m.town == town)
    }

    /// The fee this town's next week costs the player: the base fee
    /// times the levy for the place it holds (or would hold) in the list.
    pub fn fee(&self, farm: &Farm) -> u64 {
        let k = self.members.iter().position(|m| m.town == farm.town).unwrap_or(self.members.len()).min(MAX_MEMBERSHIPS - 1);
        ((terms(farm).fee as f32 * LEVY[k] / 5.0).ceil() * 5.0) as u64
    }

    /// Join: pays for this week.
    pub fn join(&mut self, farm: &Farm, week: i64, valu: &mut u64) -> Result<u64, Refuse> {
        if self.member(farm.town).is_some() {
            return self.pay(farm, week, valu);
        }
        if self.members.len() >= MAX_MEMBERSHIPS {
            return Err(Refuse::Full);
        }
        let fee = self.fee(farm);
        if *valu < fee {
            return Err(Refuse::Broke(fee));
        }
        *valu -= fee;
        self.members.push(Membership { town: farm.town, name: farm.name(), paid_through: week, taken_week: week, taken: 0 });
        Ok(fee)
    }

    /// Pay the week due, or the week after if this one is paid.
    pub fn pay(&mut self, farm: &Farm, week: i64, valu: &mut u64) -> Result<u64, Refuse> {
        let fee = self.fee(farm);
        let m = self.member(farm.town).ok_or(Refuse::NotMember)?;
        if m.paid_through > week {
            return Err(Refuse::AheadAlready);
        }
        if *valu < fee {
            return Err(Refuse::Broke(fee));
        }
        *valu -= fee;
        let m = self.member_mut(farm.town).unwrap();
        m.paid_through = if m.paid_through < week { week } else { week + 1 };
        Ok(fee)
    }

    pub fn cancel(&mut self, town: (i32, i32)) -> bool {
        let n = self.members.len();
        self.members.retain(|m| m.town != town);
        self.members.len() != n
    }

    /// Drop memberships and takes for towns that no longer have a farm
    /// (a world update moved or removed them), returning their names.
    pub fn drop_missing(&mut self, has_farm: impl Fn((i32, i32)) -> bool) -> Vec<String> {
        let (keep, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.members).into_iter().partition(|m| has_farm(m.town));
        self.members = keep;
        self.takes.retain(|t| has_farm(t.town));
        gone.into_iter().map(|m| m.name).collect()
    }

    /// Drop every membership whose fee for a week now past was never
    /// paid, returning their names.
    pub fn lapse(&mut self, week: i64) -> Vec<String> {
        let mut gone = Vec::new();
        self.members.retain(|m| {
            let ok = m.paid_through + 1 >= week;
            if !ok {
                gone.push(m.name.clone());
            }
            ok
        });
        gone
    }

    /// Memberships whose fee for this week is still owed.
    pub fn due(&self, week: i64) -> Vec<&Membership> {
        self.members.iter().filter(|m| m.paid_through < week).collect()
    }

    /// Units of this week's allowance not yet taken, or why there are none.
    pub fn left(&self, farm: &Farm, week: i64) -> Result<u32, Refuse> {
        let m = self.member(farm.town).ok_or(Refuse::NotMember)?;
        if m.paid_through < week {
            return Err(Refuse::Unpaid);
        }
        let used = if m.taken_week == week { m.taken } else { 0 };
        Ok(terms(farm).allowance.saturating_sub(used))
    }

    /// What the player took from a store of an item since `from`.
    pub fn taken_since(&self, town: (i32, i32), item: &str, from: u64) -> u32 {
        self.takes.iter().filter(|t| t.town == town && t.item == item && t.at >= from).map(|t| t.qty).sum()
    }

    /// Take up to `qty` of `item` at game minute `minute` out of a store
    /// that has `have` of it. Returns how many were taken.
    pub fn take(&mut self, farm: &Farm, item: &str, qty: u32, minute: f64, have: u32) -> Result<u32, Refuse> {
        let week = week_of(minute);
        let left = self.left(farm, week)?;
        if left == 0 {
            return Err(Refuse::NoneLeft);
        }
        if have == 0 {
            return Err(Refuse::Empty);
        }
        let n = qty.min(left).min(have);
        let m = self.member_mut(farm.town).unwrap();
        if m.taken_week != week {
            m.taken_week = week;
            m.taken = 0;
        }
        m.taken += n;
        self.takes.push(Take { town: farm.town, at: minute.max(0.0) as u64, item: item.to_string(), qty: n });
        self.prune(minute);
        Ok(n)
    }

    /// Forget takes older than the store remembers deposits.
    pub fn prune(&mut self, minute: f64) {
        let floor = minute - (KEEP_DAYS + 1) as f64 * DAY;
        self.takes.retain(|t| t.at as f64 >= floor);
    }
}

/// What a store holds at game minute `minute`: the harvest of the last
/// fortnight less what the player took out of it.
pub fn stock(farm: &Farm, ledger: &Ledger, minute: f64, seed: u32) -> Vec<(&'static str, u32)> {
    let day = (minute / DAY).floor() as i64;
    let from = ((day - KEEP_DAYS + 1).max(0) as f64 * DAY) as u64;
    life::deposited(farm, minute, seed)
        .into_iter()
        .map(|(item, n)| (item, n.saturating_sub(ledger.taken_since(farm.town, item, from))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::farms::farms_in;
    use std::sync::Arc;

    const SEED: u32 = 0xDEAD_BEEF;

    fn farms() -> Vec<Arc<Farm>> {
        let f = farms_in(-900, -1100, 900, -60, SEED);
        assert!(f.len() >= 6, "{} farms", f.len());
        f
    }

    /// A membership of a town the world no longer has is dropped on
    /// load; live ones stay.
    #[test]
    fn prune_drops_vanished_towns() {
        let fs = farms();
        let mut l = Ledger::default();
        let mut valu = 1_000_000u64;
        l.join(&fs[0], 10, &mut valu).unwrap();
        l.members.push(Membership { town: (7, -7), name: "Gone".into(), ..Default::default() });
        l.takes.push(Take { town: (7, -7), at: 0, item: "x".into(), qty: 1 });
        let gone = l.drop_missing(|t| crate::farms::farm_of_town(t, SEED).is_some());
        assert_eq!(gone, vec!["Gone".to_string()]);
        assert_eq!(l.members.len(), 1);
        assert!(l.takes.is_empty());
    }

    #[test]
    fn no_more_than_five_memberships() {
        let fs = farms();
        let mut l = Ledger::default();
        let mut valu = 1_000_000u64;
        for f in fs.iter().take(5) {
            l.join(f, 10, &mut valu).unwrap();
        }
        assert_eq!(l.members.len(), 5);
        assert_eq!(l.join(&fs[5], 10, &mut valu), Err(Refuse::Full));
        assert!(l.cancel(fs[0].town));
        assert!(l.join(&fs[5], 10, &mut valu).is_ok());
        assert_eq!(l.members.len(), 5);
    }

    #[test]
    fn fees_are_charged_and_scale() {
        let fs = farms();
        let mut l = Ledger::default();
        let mut valu = 100_000u64;
        let base: Vec<u64> = fs.iter().take(5).map(|f| terms(f).fee).collect();
        for (k, f) in fs.iter().take(5).enumerate() {
            let before = valu;
            let paid = l.join(f, 3, &mut valu).unwrap();
            assert_eq!(before - valu, paid);
            assert!(paid >= base[k], "levy below the base fee");
            if k >= 3 {
                assert!(paid > base[k], "the {}th membership costs no more", k + 1);
            }
        }
        // Broke.
        let mut l = Ledger::default();
        let mut poor = 5u64;
        assert!(matches!(l.join(&fs[0], 3, &mut poor), Err(Refuse::Broke(_))));
        assert_eq!(poor, 5);
        assert!(l.members.is_empty());
        // A bigger farm costs more.
        let big = fs.iter().max_by_key(|f| f.area()).unwrap();
        let small = fs.iter().min_by_key(|f| f.area()).unwrap();
        assert!(terms(big).fee > terms(small).fee && terms(big).allowance > terms(small).allowance);
        for f in &fs {
            let t = terms(f);
            println!("{} ({} tiles, {:?}): fee {} valu, allowance {} units", f.name(), f.area(), f.biome, t.fee, t.allowance);
        }
    }

    #[test]
    fn unpaid_memberships_lapse_and_allowance_resets() {
        let fs = farms();
        let f = &fs[0];
        let mut l = Ledger::default();
        let mut valu = 10_000u64;
        l.join(f, 4, &mut valu).unwrap();
        let a = terms(f).allowance;
        let t = (4 * WEEK_DAYS) as f64 * DAY + 600.0;
        assert_eq!(l.left(f, 4), Ok(a));
        assert_eq!(l.take(f, "wheat", 5, t, 100), Ok(5));
        assert_eq!(l.left(f, 4), Ok(a - 5));
        assert_eq!(l.take(f, "wheat", 1000, t, 1000), Ok(a - 5));
        assert_eq!(l.take(f, "wheat", 1, t, 1000), Err(Refuse::NoneLeft));
        // Next week: due, nothing to take until paid.
        assert_eq!(l.left(f, 5), Err(Refuse::Unpaid));
        assert_eq!(l.due(5).len(), 1);
        assert!(l.lapse(5).is_empty(), "lapsed before the week was out");
        l.pay(f, 5, &mut valu).unwrap();
        assert_eq!(l.left(f, 5), Ok(a), "allowance did not reset");
        // Prepay one ahead, and no further.
        l.pay(f, 5, &mut valu).unwrap();
        assert_eq!(l.pay(f, 5, &mut valu), Err(Refuse::AheadAlready));
        // Then let it run out: week 7 unpaid, gone once week 8 starts.
        assert!(l.lapse(7).is_empty());
        assert_eq!(l.lapse(8), vec![f.name()]);
        assert!(l.member(f.town).is_none());
        assert_eq!(l.left(f, 8), Err(Refuse::NotMember));
    }

    #[test]
    fn taking_needs_membership_and_stock() {
        let fs = farms();
        let f = &fs[1];
        let mut l = Ledger::default();
        let t = 30.0 * DAY;
        assert_eq!(l.take(f, "wheat", 1, t, 50), Err(Refuse::NotMember));
        let mut valu = 10_000;
        l.join(f, week_of(t), &mut valu).unwrap();
        assert_eq!(l.take(f, "wheat", 1, t, 0), Err(Refuse::Empty));
        // Stock goes down by what was taken.
        let s0 = stock(f, &l, t, SEED);
        let (item, n) = *s0.iter().find(|s| s.1 > 0).expect("an empty store");
        let got = l.take(f, item, 3, t, n).unwrap();
        let s1 = stock(f, &l, t, SEED);
        assert_eq!(s1.iter().find(|s| s.0 == item).unwrap().1, n - got);
    }
}
