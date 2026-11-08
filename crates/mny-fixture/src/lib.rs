//! Generates a large, deterministic Money (.mny) file for testing, together
//! with the results a correct reader must find in it.
//!
//! The file is built from Money 2005's `sample.mny`: its schema, categories,
//! currencies and settings are kept, and the account, transaction,
//! investment, bill and budget tables are replaced with ~11 years
//! (2016-01 → 2026-10) of household finances covering every structure the
//! reader understands: splits, transfers (incl. cross-currency), loan
//! payments, investment buys/sells/dividends with linked cash accounts,
//! assets, a closed account, a watch list, scheduled bills (monthly,
//! quarterly, yearly, weekly, finished by count or by date, not yet started)
//! and two budgets.
//!
//! Expected values are computed here, independently of `mny-model`.
//! The file is meant for MoneyRebuilt's tests; Money itself would need its
//! indexes rebuilt to open it.

pub mod rows;

use std::collections::{BTreeMap, HashMap};

use chrono::{Datelike, Duration, NaiveDate};
use mny_jet::{Database, Value};
use rows::{NO_DATE, Rng, RowMaker, ole};

// ---- identifiers -----------------------------------------------------------

pub const WATCH: i32 = 1;
pub const CHECKING: i32 = 2;
pub const SAVINGS: i32 = 3;
pub const JOINT: i32 = 4;
pub const CARD: i32 = 5;
pub const CASH: i32 = 6;
pub const PEA: i32 = 7;
pub const PEA_CASH: i32 = 8;
pub const USD_INV: i32 = 9;
pub const USD_CASH: i32 = 10;
pub const HOUSE: i32 = 11;
pub const MORTGAGE: i32 = 12;
pub const CAR: i32 = 13;
pub const OLD_SAVINGS: i32 = 14;

pub const EUR: i32 = 44;
pub const USD: i32 = 45;
/// 1 EUR = 1.085 USD (rate stored in the file, dated at the end of the data).
pub const EUR_USD: f64 = 1.085;

/// Categories of the French template (Money 2005).
pub mod cat {
    pub const SALARY: i32 = 157;
    pub const BONUS: i32 = 156;
    pub const INTEREST_INCOME: i32 = 136;
    pub const DIVIDENDS: i32 = 133;
    pub const GIFTS_RECEIVED: i32 = 147;
    pub const GROCERIES: i32 = 190;
    pub const CAFE: i32 = 191;
    pub const RESTAURANT: i32 = 192;
    pub const FUEL: i32 = 160;
    pub const CAR_INSURANCE: i32 = 163;
    pub const CAR_SERVICE: i32 = 164;
    pub const PARKING: i32 = 261;
    pub const BILLS: i32 = 165;
    pub const MOBILE: i32 = 166;
    pub const HOME_INSURANCE: i32 = 167;
    pub const ELECTRICITY: i32 = 168;
    pub const INTERNET: i32 = 170;
    pub const WATER: i32 = 174;
    pub const MORTGAGE_INTEREST: i32 = 262;
    pub const BANK_FEES: i32 = 258;
    pub const INCOME_TAX: i32 = 222;
    pub const LOCAL_TAX: i32 = 223;
    pub const CLOTHES: i32 = 240;
    pub const SHOES: i32 = 241;
    pub const CLOTHING: i32 = 181;
    pub const LEISURE: i32 = 204;
    pub const BOOKS: i32 = 212;
    pub const CINEMA: i32 = 207;
    pub const SPORT: i32 = 208;
    pub const GAMES: i32 = 211;
    pub const PHARMACY: i32 = 198;
    pub const DOCTOR: i32 = 197;
    pub const GIFTS: i32 = 245;
    pub const CHARITY: i32 = 244;
    pub const TRAVEL: i32 = 229;
    pub const LODGING: i32 = 228;
    pub const HAIRDRESSER: i32 = 249;
    pub const KIDS_MISC: i32 = 184;
    pub const CANTEEN: i32 = 187;
    pub const CHILDCARE: i32 = 188;
    pub const PET_FOOD: i32 = 216;
    pub const PET_INSURANCE: i32 = 219;
    pub const FURNITURE: i32 = 264;
    pub const COMPUTER: i32 = 256;
}

pub fn start() -> NaiveDate {
    NaiveDate::from_ymd_opt(2016, 1, 1).expect("valid")
}
pub fn end() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 10, 31).expect("valid")
}

// ---- expected results --------------------------------------------------------

#[derive(Debug, Clone)]
pub struct BillExpect {
    pub name: &'static str,
    pub start: NaiveDate,
    /// Next unpaid occurrence; `None` once the series is finished.
    pub next: Option<NaiveDate>,
    pub finished: bool,
    pub paid: i32,
}

#[derive(Debug, Clone, Default)]
pub struct Expected {
    /// Balance of every account (ten-thousandths, in the account's currency).
    pub balances: BTreeMap<i32, i64>,
    pub names: BTreeMap<i32, String>,
    /// Shares held, per (account, security).
    pub holdings: BTreeMap<(i32, i32), f64>,
    pub last_price: BTreeMap<i32, f64>,
    pub bills: BTreeMap<i32, BillExpect>,
    /// Posted top-level transactions (what a register lists).
    pub posted: usize,
    pub split_parents: usize,
    /// Per month: (income, spending) over banking/card/cash accounts.
    pub month_flow: BTreeMap<(i32, u32), (i64, i64)>,
    /// Interest line of the mortgage bill's template split (negative).
    pub mortgage_template_interest: i64,
    pub mortgage_payment: i64,
}

pub struct Fixture {
    pub bytes: Vec<u8>,
    pub expected: Expected,
    pub summary: String,
}

/// (id, name, type code, currency, opening balance, opened, related account, closed, flags)
type AccountSpec = (i32, &'static str, i32, i32, f64, NaiveDate, Option<i32>, bool, i32);

// ---- internal records --------------------------------------------------------

#[derive(Clone)]
struct Trn {
    id: i32,
    acct: Option<i32>,
    link: Option<i32>,
    dt: NaiveDate,
    amt: i64,
    cat: Option<i32>,
    pay: Option<i32>,
    grftt: u32,
    cs: i32,
    memo: Option<String>,
    num: Option<String>,
    frq: i32,
    sec: Option<i32>,
    act: i32,
}

const TRANSFER: u32 = 0x02;
const TRANSFER_TO: u32 = 0x04;
const INVEST: u32 = 0x10;
const SPLIT_PARENT: u32 = 0x20;
const SPLIT_CHILD: u32 = 0x40;
const LOAN: u32 = 0x80;
const SCHEDULED: u32 = 0x20_0000;

fn money(units: f64) -> i64 {
    (units * 100.0).round() as i64 * 100
}

struct Bill {
    name: &'static str,
    frq: i32,
    start: NaiveDate,
    max_count: Option<i32>,
    end_date: Option<NaiveDate>,
}

impl Bill {
    /// Independent occurrence arithmetic (anchored on the start date).
    fn occurrence(&self, n: i32) -> NaiveDate {
        let add_months = |d: NaiveDate, m: i32| -> NaiveDate {
            let total = d.year() * 12 + d.month0() as i32 + m;
            let (y, mo) = (total.div_euclid(12), total.rem_euclid(12) as u32 + 1);
            let mut day = d.day();
            loop {
                if let Some(x) = NaiveDate::from_ymd_opt(y, mo, day) {
                    return x;
                }
                day -= 1;
            }
        };
        match self.frq {
            2 => self.start + Duration::days(7 * n as i64),
            3 => add_months(self.start, n),
            4 => add_months(self.start, 3 * n),
            5 => add_months(self.start, 12 * n),
            _ => unreachable!(),
        }
    }

    /// Occurrences dated on or before `until`, within the series' limits.
    fn due_until(&self, until: NaiveDate) -> Vec<NaiveDate> {
        let mut v = Vec::new();
        let mut n = 0;
        loop {
            if self.max_count.is_some_and(|m| n >= m) {
                break;
            }
            let d = self.occurrence(n);
            if d > until || self.end_date.is_some_and(|e| d > e) {
                break;
            }
            v.push(d);
            n += 1;
        }
        v
    }
}

struct Gen {
    rng: Rng,
    trn: Vec<Trn>,
    split: Vec<(i32, i32, i32)>,
    xfer: Vec<(i32, i32)>,
    inv: Vec<(i32, f64, f64, i64)>,
    next_id: i32,
    payees: Vec<String>,
    payee_ids: HashMap<String, i32>,
}

impl Gen {
    fn id(&mut self) -> i32 {
        self.next_id += 1;
        self.next_id
    }

    fn payee(&mut self, name: &str) -> i32 {
        if let Some(&id) = self.payee_ids.get(name) {
            return id;
        }
        self.payees.push(name.to_string());
        let id = self.payees.len() as i32;
        self.payee_ids.insert(name.to_string(), id);
        id
    }

    fn status(dt: NaiveDate) -> i32 {
        if dt < end() - Duration::days(60) {
            2
        } else if dt < end() - Duration::days(15) {
            1
        } else {
            0
        }
    }

    fn base(&mut self, acct: i32, dt: NaiveDate, amt: i64) -> Trn {
        Trn {
            id: self.id(),
            acct: Some(acct),
            link: None,
            dt,
            amt,
            cat: None,
            pay: None,
            grftt: 0,
            cs: Self::status(dt),
            memo: None,
            num: None,
            frq: -1,
            sec: None,
            act: -1,
        }
    }

    fn simple(&mut self, acct: i32, dt: NaiveDate, amt: i64, cat: i32, payee: &str) -> i32 {
        let mut t = self.base(acct, dt, amt);
        t.cat = Some(cat);
        t.pay = Some(self.payee(payee));
        let id = t.id;
        self.trn.push(t);
        id
    }

    /// A payment of a random amount between `lo` and `hi` cents.
    fn spend(&mut self, acct: i32, dt: NaiveDate, lo: i64, hi: i64, cat: i32, payee: &str) -> i32 {
        let amt = -self.rng.range(lo, hi) * 100;
        self.simple(acct, dt, amt, cat, payee)
    }

    /// A random day of the month starting at `m`, `lo..hi` days in.
    fn day_in(&mut self, m: NaiveDate, lo: i64, hi: i64) -> NaiveDate {
        m + Duration::days(self.rng.range(lo, hi))
    }

    /// Two legs; `amt_from` < 0, `amt_to` > 0 (differ across currencies).
    fn transfer(&mut self, from: i32, to: i32, dt: NaiveDate, amt_from: i64, amt_to: i64, payee: Option<&str>) {
        let pay = payee.map(|p| self.payee(p));
        let mut a = self.base(from, dt, amt_from);
        a.link = Some(to);
        a.grftt = TRANSFER;
        a.pay = pay;
        let mut b = self.base(to, dt, amt_to);
        b.link = Some(from);
        b.grftt = TRANSFER | TRANSFER_TO;
        b.pay = pay;
        self.xfer.push((b.id, a.id));
        self.trn.push(a);
        self.trn.push(b);
    }

    fn split(&mut self, acct: i32, dt: NaiveDate, payee: &str, parts: &[(i32, i64, &str)]) {
        let pay = self.payee(payee);
        let mut p = self.base(acct, dt, parts.iter().map(|x| x.1).sum());
        p.grftt = SPLIT_PARENT;
        p.pay = Some(pay);
        let pid = p.id;
        self.trn.push(p);
        for (i, (c, a, memo)) in parts.iter().enumerate() {
            let mut ch = self.base(acct, dt, *a);
            ch.grftt = SPLIT_CHILD;
            ch.cat = Some(*c);
            ch.pay = Some(pay);
            if !memo.is_empty() {
                ch.memo = Some(memo.to_string());
            }
            self.split.push((ch.id, pid, i as i32));
            self.trn.push(ch);
        }
    }

    /// Mortgage payment from the checking account: a split of a principal
    /// transfer to the loan account and an interest expense.
    fn loan_payment(&mut self, dt: NaiveDate, principal: i64, interest: i64, frq: i32) -> i32 {
        let sched = if frq != -1 { SCHEDULED } else { 0 };
        let pay = self.payee("Banque Populaire");
        let mut p = self.base(CHECKING, dt, -(principal + interest));
        p.grftt = SPLIT_PARENT | sched;
        p.pay = Some(pay);
        p.frq = frq;
        let pid = p.id;
        self.trn.push(p);
        let mut a = self.base(CHECKING, dt, -principal);
        a.grftt = SPLIT_CHILD | TRANSFER | sched;
        a.link = Some(MORTGAGE);
        a.pay = Some(pay);
        a.frq = frq;
        let mut l = self.base(MORTGAGE, dt, principal);
        l.grftt = LOAN | TRANSFER | TRANSFER_TO | sched;
        l.link = Some(CHECKING);
        l.pay = Some(pay);
        l.frq = frq;
        let mut b = self.base(CHECKING, dt, -interest);
        b.grftt = SPLIT_CHILD | sched;
        b.cat = Some(cat::MORTGAGE_INTEREST);
        b.pay = Some(pay);
        b.frq = frq;
        self.split.push((a.id, pid, 0));
        self.split.push((b.id, pid, 1));
        self.xfer.push((l.id, a.id));
        self.trn.push(a);
        self.trn.push(l);
        self.trn.push(b);
        pid
    }

    /// act: 1 buy, 2 sell, 3 dividend. `cash_amt` is the cash-side amount.
    #[allow(clippy::too_many_arguments)]
    fn trade(&mut self, inv: i32, cash: i32, dt: NaiveDate, sec: i32, act: i32, qty: f64, price: f64, cash_amt: i64, comm: i64) {
        let mut t = self.base(inv, dt, -cash_amt);
        t.grftt = INVEST | TRANSFER;
        t.link = Some(cash);
        t.sec = Some(sec);
        t.act = act;
        if act == 3 {
            t.cat = Some(cat::DIVIDENDS);
        }
        let mut c = self.base(cash, dt, cash_amt);
        c.grftt = TRANSFER | TRANSFER_TO;
        c.link = Some(inv);
        self.inv.push((t.id, price, qty, comm));
        self.xfer.push((c.id, t.id));
        self.trn.push(t);
        self.trn.push(c);
    }
}

struct Security {
    id: i32,
    name: &'static str,
    symbol: &'static str,
    ccy: i32,
    price: f64,
    dividend: f64,
}

/// Generates the fixture from Money 2005's sample file.
pub fn generate(template: &Database) -> Fixture {
    let mut g = Gen {
        rng: Rng::new(0x4D4F_4E45_5932_3032),
        trn: Vec::new(),
        split: Vec::new(),
        xfer: Vec::new(),
        inv: Vec::new(),
        next_id: 0,
        payees: Vec::new(),
        payee_ids: HashMap::new(),
    };
    let mut exp = Expected::default();

    // -- accounts: (id, name, at, currency, opening, opened, related, closed, flags)
    let accounts: Vec<AccountSpec> = vec![
        (WATCH, "Placements et indices à suivre", 5, EUR, 0.0, start(), None, false, 0x200),
        (CHECKING, "Compte courant", 0, EUR, 2_500.0, start(), None, false, 0),
        (SAVINGS, "Livret A", 0, EUR, 5_000.0, start(), None, false, 0),
        (JOINT, "Compte joint", 0, EUR, 800.0, start(), None, false, 0),
        (CARD, "Carte Visa Premier", 1, EUR, 0.0, start(), None, false, 0),
        (CASH, "Espèces", 2, EUR, 50.0, start(), None, false, 0),
        (PEA, "PEA Boursorama", 5, EUR, 0.0, start(), Some(PEA_CASH), false, 0),
        (PEA_CASH, "PEA Boursorama (Liquidités)", 0, EUR, 0.0, start(), Some(PEA), false, 0),
        (USD_INV, "Compte-titres US", 5, USD, 0.0, start(), Some(USD_CASH), false, 0),
        (USD_CASH, "Compte-titres US (Liquidités)", 0, USD, 0.0, start(), Some(USD_INV), false, 0),
        (HOUSE, "Maison", 3, EUR, 260_000.0, start(), None, false, 0),
        (MORTGAGE, "Prêt immobilier", 6, EUR, -200_000.0, start(), Some(HOUSE), false, 0),
        (CAR, "Voiture", 3, EUR, 0.0, start(), None, false, 0),
        (OLD_SAVINGS, "Ancien livret", 0, EUR, 1_500.0, start(), None, true, 0),
    ];
    for a in &accounts {
        exp.balances.insert(a.0, money(a.4));
        exp.names.insert(a.0, a.1.to_string());
    }

    // -- securities with a monthly random-walk price.
    let mut secs = vec![
        Security { id: 1, name: "Air Liquide", symbol: "AI", ccy: EUR, price: 95.0, dividend: 2.6 },
        Security { id: 2, name: "TotalEnergies", symbol: "TTE", ccy: EUR, price: 42.0, dividend: 2.4 },
        Security { id: 3, name: "LVMH", symbol: "MC", ccy: EUR, price: 150.0, dividend: 6.0 },
        Security { id: 4, name: "Amundi MSCI World", symbol: "CW8", ccy: EUR, price: 180.0, dividend: 0.0 },
        Security { id: 5, name: "Apple", symbol: "AAPL", ccy: USD, price: 25.0, dividend: 0.5 },
        Security { id: 6, name: "Microsoft", symbol: "MSFT", ccy: USD, price: 55.0, dividend: 1.4 },
    ];
    let mut prices: Vec<(i32, NaiveDate, f64)> = Vec::new();
    let mut month_price: HashMap<(i32, i32, u32), f64> = HashMap::new();

    // -- scheduled series.
    let d = |y, m, dd| NaiveDate::from_ymd_opt(y, m, dd).expect("valid");
    let bills = vec![
        (1, Bill { name: "Salaire", frq: 3, start: d(2016, 1, 25), max_count: None, end_date: None }),
        (2, Bill { name: "Prêt immobilier", frq: 3, start: d(2016, 2, 5), max_count: Some(240), end_date: None }),
        (3, Bill { name: "Mobile", frq: 3, start: d(2016, 1, 12), max_count: None, end_date: None }),
        (4, Bill { name: "Internet", frq: 3, start: d(2016, 1, 3), max_count: None, end_date: None }),
        (5, Bill { name: "Électricité", frq: 3, start: d(2016, 1, 18), max_count: None, end_date: None }),
        (6, Bill { name: "Eau", frq: 4, start: d(2016, 3, 15), max_count: None, end_date: None }),
        (7, Bill { name: "Assurance habitation", frq: 5, start: d(2016, 1, 10), max_count: None, end_date: None }),
        (8, Bill { name: "Assurance auto", frq: 3, start: d(2016, 1, 8), max_count: None, end_date: None }),
        (9, Bill { name: "Impôt prélevé", frq: 3, start: d(2019, 1, 15), max_count: None, end_date: None }),
        (10, Bill { name: "Salle de sport", frq: 3, start: d(2024, 1, 6), max_count: Some(12), end_date: None }),
        (11, Bill { name: "Streaming", frq: 3, start: d(2021, 5, 20), max_count: None, end_date: Some(d(2025, 12, 20)) }),
        (12, Bill { name: "Argent de poche", frq: 2, start: d(2025, 9, 1), max_count: None, end_date: None }),
        (13, Bill { name: "Épargne Livret A", frq: 3, start: d(2016, 1, 26), max_count: None, end_date: None }),
        (14, Bill { name: "Parking", frq: 3, start: d(2022, 1, 2), max_count: None, end_date: None }),
        (15, Bill { name: "Assurance animaux", frq: 3, start: d(2020, 6, 28), max_count: None, end_date: None }),
        (16, Bill { name: "Crèche", frq: 3, start: d(2026, 12, 1), max_count: None, end_date: None }),
    ];

    // Mortgage amortisation: 200 000 at 1.6 % over 240 months.
    let rate: f64 = 0.016 / 12.0;
    let payment: f64 = {
        let p: f64 = 200_000.0 * rate / (1.0 - (1.0 + rate).powi(-240));
        (p * 100.0).round() / 100.0
    };
    exp.mortgage_payment = money(payment);
    let mut loan_balance = 200_000.0f64;
    let next_split = |bal: &mut f64| -> (i64, i64) {
        let interest = (*bal * rate * 100.0).round() / 100.0;
        let principal = ((payment - interest) * 100.0).round() / 100.0;
        *bal -= principal;
        (money(principal), money(interest))
    };

    // Post every due occurrence of the bills.
    let mut paid: BTreeMap<i32, i32> = BTreeMap::new();
    for (id, b) in &bills {
        let due = b.due_until(end());
        paid.insert(*id, due.len() as i32);
        for (k, &dt) in due.iter().enumerate() {
            match id {
                1 => {
                    g.simple(CHECKING, dt, money(salary(dt.year())), cat::SALARY, "Société Dupont");
                }
                2 => {
                    let (p, i) = next_split(&mut loan_balance);
                    g.loan_payment(dt, p, i, -1);
                }
                3 => {
                    g.simple(CHECKING, dt, money(-19.99), cat::MOBILE, "Orange");
                }
                4 => {
                    g.simple(CHECKING, dt, money(-29.99), cat::INTERNET, "Free");
                }
                5 => {
                    let amt = 60.0 + 40.0 * ((dt.month() as f64 - 1.0) / 11.0 * std::f64::consts::PI * 2.0).cos().abs();
                    g.simple(CHECKING, dt, money(-(amt * 100.0).round() / 100.0), cat::ELECTRICITY, "EDF");
                }
                6 => {
                    g.simple(CHECKING, dt, money(-96.0), cat::WATER, "Veolia");
                }
                7 => {
                    g.simple(CHECKING, dt, money(-312.0), cat::HOME_INSURANCE, "MAIF");
                }
                8 => {
                    g.simple(CHECKING, dt, money(-45.0), cat::CAR_INSURANCE, "Groupama");
                }
                9 => {
                    g.simple(CHECKING, dt, money(-180.0), cat::INCOME_TAX, "DGFiP");
                }
                10 => {
                    g.simple(CHECKING, dt, money(-35.0), cat::SPORT, "Basic Fit");
                }
                11 => {
                    g.simple(CHECKING, dt, money(-12.99), cat::GAMES, "Netflix");
                }
                12 => {
                    g.simple(CHECKING, dt, money(-15.0), cat::KIDS_MISC, "Argent de poche");
                }
                13 => {
                    g.transfer(CHECKING, SAVINGS, dt, money(-200.0), money(200.0), Some("Virement épargne"));
                }
                14 => {
                    g.simple(CHECKING, dt, money(-30.0), cat::PARKING, "Indigo");
                }
                15 => {
                    g.simple(CHECKING, dt, money(-12.0), cat::PET_INSURANCE, "SantéVet");
                }
                _ => {}
            }
            let _ = k;
        }
    }

    // Day-to-day activity, month by month.
    let mut m = start();
    let mut card_month_total: i64 = 0;
    let groceries = ["Carrefour", "Leclerc", "Intermarché", "Lidl", "Monoprix"];
    let restaurants = ["Le Bistrot", "Pizzeria Napoli", "Sushi Zen", "Crêperie Bretonne", "Brasserie du Port"];
    let shops = ["Fnac", "Decathlon", "Zara", "Amazon", "Cultura", "Kiabi"];
    while m <= end() {
        let (y, mo) = (m.year(), m.month());
        let last_day = rows_month_end(m);

        // Prices: random walk, recorded at month end.
        for s in &mut secs {
            let shock = (g.rng.unit() - 0.45) * 0.10;
            s.price = (s.price * (1.0 + shock)).max(1.0);
            let px = (s.price * 100.0).round() / 100.0;
            month_price.insert((s.id, y, mo), px);
            prices.push((s.id, last_day, px));
        }

        // Groceries every week, some split with pharmacy items.
        let mut day = m + Duration::days(g.rng.range(0, 6));
        while day.month() == mo && day <= end() {
            let amt = g.rng.range(4_500, 14_000);
            let shop = *g.rng.pick(&groceries);
            if g.rng.chance(15) {
                let ph = g.rng.range(500, 2_500);
                g.split(CHECKING, day, shop, &[(cat::GROCERIES, -amt * 100, "Courses"), (cat::PHARMACY, -ph * 100, "Parapharmacie")]);
            } else {
                g.simple(CHECKING, day, -amt * 100, cat::GROCERIES, shop);
            }
            day += Duration::days(7);
        }
        // Restaurants, cafés, fuel.
        for _ in 0..g.rng.range(2, 5) {
            let dt = m + Duration::days(g.rng.range(0, 27));
            if dt <= end() {
                let r = *g.rng.pick(&restaurants);
                g.spend(CHECKING, dt, 1_800, 9_000, cat::RESTAURANT, r);
            }
        }
        for _ in 0..2 {
            let dt = m + Duration::days(g.rng.range(0, 27));
            if dt <= end() {
                g.spend(CHECKING, dt, 4_000, 7_500, cat::FUEL, "TotalEnergies Station");
            }
        }
        // Credit card purchases, paid off on the 10th of the next month.
        let mut month_card = 0;
        for _ in 0..g.rng.range(4, 9) {
            let dt = m + Duration::days(g.rng.range(0, 27));
            if dt > end() {
                continue;
            }
            let (c, lo, hi) = *g.rng.pick(&[
                (cat::CLOTHES, 1_500, 9_000),
                (cat::SHOES, 3_000, 12_000),
                (cat::BOOKS, 800, 3_500),
                (cat::CINEMA, 900, 2_500),
                (cat::GAMES, 1_500, 7_000),
                (cat::COMPUTER, 2_000, 30_000),
                (cat::CAFE, 300, 1_200),
                (cat::HAIRDRESSER, 2_000, 6_000),
            ]);
            let amt = -g.rng.range(lo, hi) * 100;
            let shop = *g.rng.pick(&shops);
            g.simple(CARD, dt, amt, c, shop);
            month_card += amt;
        }
        if card_month_total != 0 {
            let dt = m + Duration::days(9);
            g.transfer(CHECKING, CARD, dt, card_month_total, -card_month_total, Some("Prélèvement carte"));
        }
        card_month_total = month_card;

        // Cash: monthly withdrawal, spent in small amounts.
        g.transfer(CHECKING, CASH, m + Duration::days(2), money(-90.0), money(90.0), Some("Retrait DAB"));
        for _ in 0..5 {
            let dt = m + Duration::days(g.rng.range(3, 27));
            if dt <= end() {
                let c = *g.rng.pick(&[cat::CAFE, cat::GROCERIES, cat::GIFTS]);
                g.spend(CASH, dt, 800, 2_400, c, "Boulangerie");
            }
        }

        // Joint account: monthly contribution, shared spending, summer holidays.
        g.transfer(CHECKING, JOINT, m, money(-350.0), money(350.0), Some("Virement compte joint"));
        g.spend(JOINT, m + Duration::days(14), 20_000, 30_000, cat::GROCERIES, "Biocoop");
        if mo == 7 {
            g.split(
                JOINT,
                m + Duration::days(10),
                "Gîtes de France",
                &[(cat::LODGING, money(-650.0), "Location"), (cat::TRAVEL, money(-180.0), "Péages et essence")],
            );
        }
        if mo == 12 {
            g.spend(CHECKING, m + Duration::days(15), 15_000, 40_000, cat::GIFTS, "Galeries Lafayette");
            g.simple(CHECKING, m + Duration::days(20), money(-50.0), cat::CHARITY, "Restos du Cœur");
        }
        if mo == 6 {
            g.simple(CHECKING, m + Duration::days(25), money(1_200.0), cat::BONUS, "Société Dupont");
        }
        if mo == 10 {
            g.simple(CHECKING, m + Duration::days(14), money(-1_050.0), cat::LOCAL_TAX, "Trésor Public");
        }
        if g.rng.chance(20) {
            let dt = g.day_in(m, 1, 27);
            g.spend(CHECKING, dt, 2_500, 6_000, cat::DOCTOR, "Dr Martin");
        }
        let dt = g.day_in(m, 1, 27);
        g.spend(CHECKING, dt, 2_500, 4_500, cat::PET_FOOD, "Animalis");

        // Savings interest at year end.
        if mo == 12 {
            let bal = balance_of(&g, &exp, SAVINGS, last_day);
            let interest = (bal as f64 * 0.01 / 10_000.0 * 100.0).round() as i64 * 100;
            g.simple(SAVINGS, last_day, interest, cat::INTEREST_INCOME, "Intérêts Livret A");
        }

        // Asset revaluations (uncategorised entries in asset accounts).
        if mo == 12 && y < 2026 {
            let bal = balance_of(&g, &exp, HOUSE, last_day);
            let up = (bal as f64 * 0.02 / 10_000.0).round() as i64 * 10_000;
            let mut t = g.base(HOUSE, last_day, up);
            t.memo = Some("Réévaluation annuelle".into());
            g.trn.push(t);
        }
        if y == 2019 && mo == 3 {
            g.transfer(SAVINGS, CAR, m, money(-22_000.0), money(22_000.0), Some("Achat voiture"));
            g.simple(CHECKING, m + Duration::days(3), money(-350.0), cat::CAR_SERVICE, "Carte grise");
        }
        if mo == 3 && y > 2019 {
            let mut t = g.base(CAR, m, money(-2_000.0));
            t.memo = Some("Dépréciation".into());
            g.trn.push(t);
        }
        if mo == 9 && y >= 2019 {
            g.spend(CHECKING, m + Duration::days(12), 15_000, 45_000, cat::CAR_SERVICE, "Garage Leclerc");
        }

        // Closed account: emptied into the Livret A in June 2017.
        if y == 2017 && mo == 6 {
            g.transfer(OLD_SAVINGS, SAVINGS, m, money(-1_500.0), money(1_500.0), Some("Clôture ancien livret"));
        }

        // PEA: monthly funding, quarterly buys, yearly dividends, one sale.
        if (y, mo) >= (2016, 3) {
            g.transfer(CHECKING, PEA_CASH, m + Duration::days(26), money(-300.0), money(300.0), Some("Versement PEA"));
        }
        if mo % 3 == 0 && (y, mo) >= (2016, 3) {
            let s = *g.rng.pick(&[1, 2, 3, 4]);
            let px = month_price[&(s, y, mo)];
            let cash = balance_of(&g, &exp, PEA_CASH, m + Duration::days(27));
            let comm = money(2.5);
            let qty = ((cash - comm) as f64 / 10_000.0 / px).floor();
            if qty >= 1.0 {
                let cost = money(qty * px) + comm;
                g.trade(PEA, PEA_CASH, m + Duration::days(27), s, 1, qty, px, -cost, comm);
                *exp.holdings.entry((PEA, s)).or_default() += qty;
            }
        }
        if mo == 5 {
            for s in [1, 2, 3] {
                let held = exp.holdings.get(&(PEA, s)).copied().unwrap_or(0.0);
                if held >= 1.0 {
                    let div = money(held * secs[(s - 1) as usize].dividend);
                    g.trade(PEA, PEA_CASH, m + Duration::days(20), s, 3, 0.0, 0.0, div, 0);
                }
            }
        }
        if (y, mo) == (2021, 11) {
            let held = exp.holdings.get(&(PEA, 3)).copied().unwrap_or(0.0);
            let qty = (held / 2.0).floor();
            if qty >= 1.0 {
                let px = month_price[&(3, y, mo)];
                let comm = money(2.5);
                g.trade(PEA, PEA_CASH, m + Duration::days(15), 3, 2, qty, px, money(qty * px) - comm, comm);
                *exp.holdings.entry((PEA, 3)).or_default() -= qty;
            }
        }

        // US account: yearly EUR→USD funding (cross-currency), February buys.
        if mo == 1 {
            let fx = 1.05 + 0.02 * ((y - 2016) % 5) as f64;
            g.transfer(CHECKING, USD_CASH, m + Duration::days(20), money(-1_000.0), money(1_000.0 * fx), Some("Change EUR/USD"));
        }
        if mo == 2 {
            for s in [5, 6] {
                let px = month_price[&(s, y, mo)];
                let cash = balance_of(&g, &exp, USD_CASH, m + Duration::days(10));
                let comm = money(1.0);
                let qty = ((cash / 2 - comm) as f64 / 10_000.0 / px).floor();
                if qty >= 1.0 {
                    let cost = money(qty * px) + comm;
                    g.trade(USD_INV, USD_CASH, m + Duration::days(10), s, 1, qty, px, -cost, comm);
                    *exp.holdings.entry((USD_INV, s)).or_default() += qty;
                }
            }
        }

        m = rows_add_month(m);
    }

    // Bill templates (one per series) and BILL rows.
    let mut templates: BTreeMap<i32, i32> = BTreeMap::new();
    for (id, b) in &bills {
        let tid = match id {
            2 => {
                let (p, i) = next_split(&mut loan_balance);
                exp.mortgage_template_interest = -i;
                g.loan_payment(b.start, p, i, b.frq)
            }
            13 => {
                let mut a = g.base(CHECKING, b.start, money(-200.0));
                a.link = Some(SAVINGS);
                a.grftt = TRANSFER | SCHEDULED;
                a.frq = b.frq;
                a.pay = Some(g.payee("Virement épargne"));
                let mut c = g.base(SAVINGS, b.start, money(200.0));
                c.link = Some(CHECKING);
                c.grftt = TRANSFER | TRANSFER_TO | SCHEDULED;
                c.frq = b.frq;
                g.xfer.push((c.id, a.id));
                let aid = a.id;
                g.trn.push(a);
                g.trn.push(c);
                aid
            }
            _ => {
                let (amt, c, payee) = match id {
                    1 => (money(salary(2026)), cat::SALARY, "Société Dupont"),
                    3 => (money(-19.99), cat::MOBILE, "Orange"),
                    4 => (money(-29.99), cat::INTERNET, "Free"),
                    5 => (money(-85.0), cat::ELECTRICITY, "EDF"),
                    6 => (money(-96.0), cat::WATER, "Veolia"),
                    7 => (money(-312.0), cat::HOME_INSURANCE, "MAIF"),
                    8 => (money(-45.0), cat::CAR_INSURANCE, "Groupama"),
                    9 => (money(-180.0), cat::INCOME_TAX, "DGFiP"),
                    10 => (money(-35.0), cat::SPORT, "Basic Fit"),
                    11 => (money(-12.99), cat::GAMES, "Netflix"),
                    12 => (money(-15.0), cat::KIDS_MISC, "Argent de poche"),
                    14 => (money(-30.0), cat::PARKING, "Indigo"),
                    15 => (money(-12.0), cat::PET_INSURANCE, "SantéVet"),
                    16 => (money(-400.0), cat::CHILDCARE, "Crèche Les Lutins"),
                    _ => unreachable!(),
                };
                let mut t = g.base(CHECKING, b.start, amt);
                t.cat = Some(c);
                t.pay = Some(g.payee(payee));
                t.grftt = SCHEDULED;
                t.frq = b.frq;
                let tid = t.id;
                g.trn.push(t);
                tid
            }
        };
        templates.insert(*id, tid);
        let n = paid[id];
        let next = if b.max_count.is_some_and(|mx| n >= mx) { None } else { Some(b.occurrence(n)) };
        let next = next.filter(|nd| b.end_date.is_none_or(|e| *nd <= e));
        exp.bills.insert(*id, BillExpect { name: b.name, start: b.start, next, finished: next.is_none(), paid: n });
    }

    // ---- expected totals from the generated records ----
    let is_template = |t: &Trn| t.frq != -1 || t.grftt & SCHEDULED != 0;
    let default_scope = |a: i32| matches!(a, CHECKING | SAVINGS | JOINT | CARD | CASH | PEA_CASH | USD_CASH | OLD_SAVINGS);
    let mut children: HashMap<i32, Vec<&Trn>> = HashMap::new();
    let by_id: HashMap<i32, &Trn> = g.trn.iter().map(|t| (t.id, t)).collect();
    for (c, p, _) in &g.split {
        children.entry(*p).or_default().push(by_id[c]);
    }
    for t in g.trn.iter().filter(|t| !is_template(t) && t.grftt & SPLIT_CHILD == 0) {
        let a = t.acct.expect("posted lines have an account");
        *exp.balances.get_mut(&a).expect("known account") += t.amt;
        exp.posted += 1;
        if t.grftt & SPLIT_PARENT != 0 {
            exp.split_parents += 1;
        }
        if !default_scope(a) || t.dt > end() {
            continue;
        }
        let lines: Vec<(i32, i64)> = if t.grftt & SPLIT_PARENT != 0 {
            children[&t.id].iter().filter(|c| c.link.is_none()).filter_map(|c| Some((c.cat?, c.amt))).collect()
        } else if t.link.is_some() || t.grftt & INVEST != 0 {
            Vec::new()
        } else {
            t.cat.map(|c| (c, t.amt)).into_iter().collect()
        };
        let e = exp.month_flow.entry((t.dt.year(), t.dt.month())).or_default();
        for (c, amt) in lines {
            if is_income_category(c) {
                e.0 += amt;
            } else {
                e.1 -= amt;
            }
        }
    }
    for s in &secs {
        exp.last_price.insert(s.id, (s.price * 100.0).round() / 100.0);
    }

    // ---- write the tables ----
    let bytes = write_tables(template, &g, &accounts, &secs, &prices, &bills, &paid, &templates);
    let summary = format!(
        "{} accounts, {} transaction rows ({} posted, {} splits), {} payees, {} securities, {} prices, {} bills",
        accounts.len(),
        g.trn.len(),
        exp.posted,
        exp.split_parents,
        g.payees.len(),
        secs.len(),
        prices.len(),
        bills.len()
    );
    Fixture { bytes, expected: exp, summary }
}

/// Net monthly salary: 3 250 € in 2016, +2.5 % a year, rounded to the euro.
pub fn salary(year: i32) -> f64 {
    (3_250.0 * (1.0 + 0.025 * (year - 2016) as f64)).round()
}

fn is_income_category(c: i32) -> bool {
    // Income categories of the French template live under handle 130 (132..158).
    (132..=158).contains(&c)
}

fn rows_month_end(d: NaiveDate) -> NaiveDate {
    rows_add_month(NaiveDate::from_ymd_opt(d.year(), d.month(), 1).expect("valid")) - Duration::days(1)
}

fn rows_add_month(d: NaiveDate) -> NaiveDate {
    let (y, m) = if d.month() == 12 { (d.year() + 1, 1) } else { (d.year(), d.month() + 1) };
    NaiveDate::from_ymd_opt(y, m, 1).expect("valid")
}

/// Balance of an account up to and including `dt` from the records so far.
fn balance_of(g: &Gen, exp: &Expected, acct: i32, dt: NaiveDate) -> i64 {
    exp.balances[&acct]
        + g.trn.iter().filter(|t| t.acct == Some(acct) && t.dt <= dt && t.frq == -1 && t.grftt & SPLIT_CHILD == 0).map(|t| t.amt).sum::<i64>()
}

#[allow(clippy::too_many_arguments)]
fn write_tables(
    db: &Database,
    g: &Gen,
    accounts: &[AccountSpec],
    secs: &[Security],
    prices: &[(i32, NaiveDate, f64)],
    bills: &[(i32, Bill)],
    paid: &BTreeMap<i32, i32>,
    templates: &BTreeMap<i32, i32>,
) -> Vec<u8> {
    let mut rng = Rng::new(7);
    let serial = Value::DateTime(ole(end()) + 0.5);
    let opt = |v: Option<i32>| v.map_or(Value::Null, Value::Long);
    let mut b = db.builder().expect("builder");

    // ACCT
    let by_type: Vec<(i32, RowMaker)> =
        [0, 1, 3, 5, 6].iter().map(|&at| (at, RowMaker::new(db, "ACCT", move |r| r.get("at").as_i64() == Some(at as i64)))).collect();
    let acct_rows: Vec<Vec<Value>> = accounts
        .iter()
        .map(|&(id, name, at, ccy, open, opened, rel, closed, flags)| {
            let mk = &by_type.iter().find(|(t, _)| *t == if at == 2 { 0 } else { at }).expect("template type").1;
            mk.row(&[
                ("hacct", Value::Long(id)),
                ("szFull", Value::Text(name.into())),
                ("at", Value::Long(at)),
                ("hcrnc", Value::Long(ccy)),
                ("amtOpen", Value::Money(money(open))),
                ("dtOpen", Value::DateTime(ole(opened))),
                ("hacctRel", opt(rel)),
                ("fClosed", Value::Bool(closed)),
                ("fFavorite", Value::Bool(id == CHECKING || id == SAVINGS)),
                ("grfFlags", Value::Long(flags)),
                ("sguid", Value::Guid(rng.guid())),
                ("dtSerial", serial.clone()),
            ])
        })
        .collect();
    let acct_mk = RowMaker::new(db, "ACCT", |_| true);
    b.replace_rows(&acct_mk.table, &acct_rows).expect("ACCT");

    // PAY
    let pay_mk = RowMaker::new(db, "PAY", |r| r.get("hpay").as_i64() == Some(2));
    let pay_rows: Vec<Vec<Value>> = g
        .payees
        .iter()
        .enumerate()
        .map(|(i, name)| {
            pay_mk.row(&[
                ("hpay", Value::Long(i as i32 + 1)),
                ("szFull", Value::Text(name.clone())),
                ("sguid", Value::Guid(rng.guid())),
                ("dtSerial", serial.clone()),
            ])
        })
        .collect();
    b.replace_rows(&pay_mk.table, &pay_rows).expect("PAY");

    // SEC & SP
    let sec_mk = RowMaker::new(db, "SEC", |r| r.get("hsec").as_i64() == Some(5));
    let sec_rows: Vec<Vec<Value>> = secs
        .iter()
        .map(|s| {
            sec_mk.row(&[
                ("hsec", Value::Long(s.id)),
                ("szFull", Value::Text(s.name.into())),
                ("szSymbol", Value::Text(s.symbol.into())),
                ("hcrnc", Value::Long(s.ccy)),
                ("sguid", Value::Guid(rng.guid())),
                ("dtSerial", serial.clone()),
            ])
        })
        .collect();
    b.replace_rows(&sec_mk.table, &sec_rows).expect("SEC");
    let sp_mk = RowMaker::new(db, "SP", |_| true);
    let sp_rows: Vec<Vec<Value>> = prices
        .iter()
        .enumerate()
        .map(|(i, (sec, dt, px))| {
            sp_mk.row(&[
                ("hsp", Value::Long(i as i32 + 1)),
                ("hsec", Value::Long(*sec)),
                ("dt", Value::DateTime(ole(*dt))),
                ("dPrice", Value::Double(*px)),
                ("dtSerial", serial.clone()),
            ])
        })
        .collect();
    b.replace_rows(&sp_mk.table, &sp_rows).expect("SP");

    // TRN
    let trn_mk = RowMaker::new(db, "TRN", |r| r.get("htrn").as_i64() == Some(16));
    let acct_ccy: HashMap<i32, i32> = accounts.iter().map(|a| (a.0, a.3)).collect();
    let trn_rows: Vec<Vec<Value>> = g
        .trn
        .iter()
        .map(|t| {
            let mut sets = vec![
                ("htrn", Value::Long(t.id)),
                ("hacct", opt(t.acct)),
                ("hacctLink", opt(t.link)),
                ("dt", Value::DateTime(ole(t.dt))),
                ("dtSent", Value::DateTime(NO_DATE)),
                ("dtCleared", Value::DateTime(NO_DATE)),
                ("dtPost", Value::DateTime(NO_DATE)),
                ("cs", Value::Long(t.cs)),
                ("hsec", opt(t.sec)),
                ("amt", Value::Money(t.amt)),
                ("amtUser", Value::Money(t.amt)),
                ("szId", t.num.clone().map_or(Value::Null, Value::Text)),
                ("hcat", opt(t.cat)),
                ("frq", Value::Long(t.frq)),
                ("cFrqInst", if t.frq == -1 { Value::Null } else { Value::Double(1.0) }),
                ("mMemo", t.memo.clone().map_or(Value::Null, Value::Text)),
                ("grftt", Value::Long(t.grftt as i32)),
                ("act", Value::Long(t.act)),
                ("lHpay", Value::Long(t.pay.unwrap_or(-1))),
                ("lHcrncUser", Value::Long(t.acct.and_then(|a| acct_ccy.get(&a).copied()).unwrap_or(EUR))),
                ("sguid", Value::Guid(rng.guid())),
                ("dtSerial", serial.clone()),
            ];
            sets.retain(|(n, _)| trn_mk.has(n));
            trn_mk.row(&sets)
        })
        .collect();
    b.replace_rows(&trn_mk.table, &trn_rows).expect("TRN");

    let split_mk = RowMaker::new(db, "TRN_SPLIT", |_| true);
    let split_rows: Vec<Vec<Value>> = g
        .split
        .iter()
        .map(|(c, p, i)| split_mk.row(&[("htrn", Value::Long(*c)), ("htrnParent", Value::Long(*p)), ("iSplit", Value::Long(*i))]))
        .collect();
    b.replace_rows(&split_mk.table, &split_rows).expect("TRN_SPLIT");

    let xfer_mk = RowMaker::new(db, "TRN_XFER", |_| true);
    let xfer_rows: Vec<Vec<Value>> =
        g.xfer.iter().map(|(f, l)| xfer_mk.row(&[("htrnFrom", Value::Long(*f)), ("htrnLink", Value::Long(*l))])).collect();
    b.replace_rows(&xfer_mk.table, &xfer_rows).expect("TRN_XFER");

    let inv_mk = RowMaker::new(db, "TRN_INV", |_| true);
    let inv_rows: Vec<Vec<Value>> = g
        .inv
        .iter()
        .map(|(id, px, qty, comm)| {
            inv_mk.row(&[
                ("htrn", Value::Long(*id)),
                ("dPrice", Value::Double(*px)),
                ("qty", Value::Double(*qty)),
                ("amtCmn", Value::Money(*comm)),
                ("amtCmnUser", Value::Money(*comm)),
            ])
        })
        .collect();
    b.replace_rows(&inv_mk.table, &inv_rows).expect("TRN_INV");

    // BILL
    let bill_mk = RowMaker::new(db, "BILL", |_| true);
    let never = Value::DateTime(ole(NaiveDate::from_ymd_opt(2200, 12, 31).expect("valid")));
    let bill_rows: Vec<Vec<Value>> = bills
        .iter()
        .map(|(id, bl)| {
            bill_mk.row(&[
                ("hbill", Value::Long(*id)),
                ("st", Value::Long(3)),
                ("frq", Value::Long(bl.frq)),
                ("cFrqInst", Value::Double(1.0)),
                ("dt", Value::DateTime(ole(bl.start))),
                ("iinstNextUnpaid", Value::Long(paid[id])),
                ("dtMax", bl.end_date.map_or(never.clone(), |e| Value::DateTime(ole(e)))),
                ("cInstMax", Value::Long(bl.max_count.unwrap_or(-1))),
                ("cDaysAutoEnter", Value::Long(-1)),
                ("hbillHead", Value::Long(*id)),
                ("iinst", Value::Long(0)),
                ("lHtrn", Value::Long(templates[id])),
                ("sguid", Value::Guid(rng.guid())),
                ("dtSerial", serial.clone()),
            ])
        })
        .collect();
    b.replace_rows(&bill_mk.table, &bill_rows).expect("BILL");

    // Budgets: #1 is the main one (amounts + bills), #2 an alternative.
    let bgt_mk = RowMaker::new(db, "BGT", |r| r.get("hbgt").as_i64() == Some(3));
    let bgt_rows = vec![
        bgt_mk.row(&[
            ("hbgt", Value::Long(1)),
            ("szFull", Value::Text(String::new())),
            ("fSimple", Value::Bool(false)),
            ("dtStart", Value::DateTime(NO_DATE)),
            ("dtEnd", Value::DateTime(NO_DATE)),
            ("sguid", Value::Guid(rng.guid())),
            ("dtSerial", Value::DateTime(ole(NaiveDate::from_ymd_opt(2025, 1, 5).expect("valid")))),
        ]),
        bgt_mk.row(&[
            ("hbgt", Value::Long(2)),
            ("szFull", Value::Text("Budget serré".into())),
            ("fSimple", Value::Bool(false)),
            ("dtStart", Value::DateTime(NO_DATE)),
            ("dtEnd", Value::DateTime(NO_DATE)),
            ("sguid", Value::Guid(rng.guid())),
            ("dtSerial", serial.clone()),
        ]),
    ];
    b.replace_rows(&bgt_mk.table, &bgt_rows).expect("BGT");
    let bkt_mk = RowMaker::new(db, "BGT_BKT", |_| true);
    let bkt_rows: Vec<Vec<Value>> = [(1, 1, 0, "Revenu régulier"), (2, 1, 1, "Dépenses"), (3, 2, 0, "Revenus"), (4, 2, 1, "Dépenses")]
        .iter()
        .map(|&(id, bgt, bbt, name)| {
            bkt_mk.row(&[
                ("hbgtbkt", Value::Long(id)),
                ("bbt", Value::Long(bbt)),
                ("szFull", Value::Text(name.into())),
                ("hbgt", Value::Long(bgt)),
                ("sguid", Value::Guid(rng.guid())),
            ])
        })
        .collect();
    b.replace_rows(&bkt_mk.table, &bkt_rows).expect("BGT_BKT");
    let itm_mk = RowMaker::new(db, "BGT_ITM", |_| true);
    let items: Vec<(i32, i32, f64, i32)> = budget_items();
    let itm_rows: Vec<Vec<Value>> = items
        .iter()
        .enumerate()
        .map(|(i, &(bgt, c, amt, frq))| {
            let mut sets = vec![
                ("hbgtitm", Value::Long(i as i32 + 1)),
                ("hbgt", Value::Long(bgt)),
                ("hcat", Value::Long(c)),
                ("szFull", Value::Null),
                ("bif", Value::Long(8)),
                ("amtPerFrq", Value::Money(money(amt))),
                ("frq", Value::Long(frq)),
                ("cFrqInst", Value::Double(1.0)),
                (
                    "hbgtbkt",
                    Value::Long(if bgt == 1 {
                        if amt > 0.0 { 1 } else { 2 }
                    } else if amt > 0.0 {
                        3
                    } else {
                        4
                    }),
                ),
                ("dt", Value::DateTime(NO_DATE)),
                ("sguid", Value::Guid(rng.guid())),
                ("dtSerial", serial.clone()),
            ];
            for k in 1..=12 {
                sets.push((AMT_COLS[k - 1], Value::Null));
            }
            itm_mk.row(&sets)
        })
        .collect();
    b.replace_rows(&itm_mk.table, &itm_rows).expect("BGT_ITM");

    // Exchange rates: keep the template's, add a recent EUR→USD one.
    let fx_mk = RowMaker::new(db, "CRNC_EXCHG", |r| r.get("hcrncTo").as_i64() == Some(USD as i64));
    let mut fx_rows: Vec<Vec<Value>> = fx_mk.table.rows(db).expect("fx rows").iter().map(|r| r.values().to_vec()).collect();
    // The current EUR→USD rate: update the existing pair (the pair is a unique key).
    let (c_from, c_to, c_rate, c_dt, c_hist) =
        (fx_mk.table.col("hcrncFrom"), fx_mk.table.col("hcrncTo"), fx_mk.table.col("rate"), fx_mk.table.col("dt"), fx_mk.table.col("fHist"));
    let current = fx_rows.iter().position(|r| {
        let get = |c: Option<usize>| c.map_or(&Value::Null, |i| &r[i]);
        get(c_from).as_i64() == Some(EUR as i64) && get(c_to).as_i64() == Some(USD as i64) && !get(c_hist).as_bool()
    });
    match current {
        Some(i) => {
            fx_rows[i][c_rate.expect("rate")] = Value::Double(EUR_USD);
            fx_rows[i][c_dt.expect("dt")] = Value::DateTime(ole(end()));
        }
        None => fx_rows.push(fx_mk.row(&[
            ("hcrncFrom", Value::Long(EUR)),
            ("hcrncTo", Value::Long(USD)),
            ("rate", Value::Double(EUR_USD)),
            ("dt", Value::DateTime(ole(end()))),
        ])),
    }
    b.replace_rows(&fx_mk.table, &fx_rows).expect("CRNC_EXCHG");

    b.to_bytes().expect("write")
}

const AMT_COLS: [&str; 12] = ["amt1", "amt2", "amt3", "amt4", "amt5", "amt6", "amt7", "amt8", "amt9", "amt10", "amt11", "amt12"];

/// (budget, category, amount per period, frequency code).
pub fn budget_items() -> Vec<(i32, i32, f64, i32)> {
    vec![
        // Budget 1: bills fill in rent-like lines whose amount is 0.
        (1, cat::SALARY, 0.0, 3),
        (1, cat::BONUS, 1_200.0, 5),
        (1, cat::GROCERIES, -90.0, 2),
        (1, cat::CAFE, -25.0, 3),
        (1, cat::RESTAURANT, -120.0, 3),
        (1, cat::FUEL, -110.0, 3),
        (1, cat::CAR_INSURANCE, 0.0, 3),
        (1, cat::CAR_SERVICE, -600.0, 5),
        (1, cat::BILLS, 0.0, 3),
        (1, cat::LEISURE, -150.0, 3),
        (1, cat::CLOTHING, -80.0, 3),
        (1, cat::INCOME_TAX, 0.0, 3),
        (1, cat::PHARMACY, -20.0, 3),
        (1, cat::MORTGAGE_INTEREST, 0.0, 3),
        // Budget 2: an alternative plan.
        (2, cat::SALARY, 3_000.0, 3),
        (2, cat::GROCERIES, -70.0, 2),
        (2, cat::RESTAURANT, -60.0, 3),
        (2, cat::BILLS, -250.0, 3),
    ]
}
