//! Loans: the terms Money's loan wizard stores in `ACCT`, the amortization
//! schedule, and the principal/interest split of each payment.
//!
//! Money keeps a loan payment series as a split whose first line transfers
//! the whole payment to the loan account ("Capital") and whose second line,
//! in the loan's interest category, is 0 ("Intérêts"); the split between
//! the two is worked out when a payment is recorded, from the balance still
//! owed. MoneyRebuilt does the same.

use chrono::NaiveDate;

use crate::edit::{EditError, EditResult, LineInput, ScheduleEnd, ScheduleInput, Target, TxnInput};
use crate::*;

/// Terms of a loan account (`ACCT`). The amount borrowed is the account's
/// opening balance and the loan date its opening date.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LoanTerms {
    /// Annual interest rate in percent (`rateUser`).
    pub rate: f64,
    /// How often payments are made (`frq`, `cFrqInst`).
    pub frequency: Frequency,
    /// How often interest compounds (`frqCpd`, `cFrqInstCpd`); usually the
    /// payment frequency.
    pub compounding: Frequency,
    /// Number of payments (`iPmtMax`).
    pub payments: i32,
    /// Principal and interest paid each time (`amtPI`, stored negative for a
    /// loan you owe).
    pub payment: Amount,
    /// The whole payment, fees included (`amtPayment`).
    pub total_payment: Amount,
    /// Left to pay with the last payment (`amtBalloon`).
    pub balloon: Amount,
    /// Category of the interest (`hcatInterest`).
    pub interest_category: Option<CategoryId>,
    /// Money lent rather than borrowed (`fLent`).
    pub lent: bool,
}

impl LoanTerms {
    /// Interest rate per payment period, as a fraction.
    pub fn periodic_rate(&self) -> f64 {
        let n = self.frequency.per_year();
        if self.rate <= 0.0 || n <= 0.0 {
            return 0.0;
        }
        let m = self.compounding.per_year();
        let r = self.rate / 100.0;
        if m <= 0.0 || (m - n).abs() < 1e-9 { r / n } else { (1.0 + r / m).powf(m / n) - 1.0 }
    }
}

/// The payment that pays off `principal` in `payments` periods at
/// `periodic_rate`, leaving `balloon` for the last payment.
pub fn payment_for(principal: Amount, periodic_rate: f64, payments: i32, balloon: Amount) -> Amount {
    if payments <= 0 {
        return Amount::ZERO;
    }
    let (p, b, n, i) = (principal.to_f64(), balloon.to_f64(), f64::from(payments), periodic_rate);
    let v = if i.abs() < 1e-12 { (p - b) / n } else { (p - b / (1.0 + i).powf(n)) * i / (1.0 - (1.0 + i).powf(-n)) };
    cents(v)
}

/// Rounds to the cent.
fn cents(v: f64) -> Amount {
    Amount(((v * 100.0).round() as i64) * (Amount::SCALE / 100))
}

/// One payment of a schedule. Amounts are positive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Installment {
    /// 1-based.
    pub n: i32,
    pub date: NaiveDate,
    pub payment: Amount,
    pub interest: Amount,
    pub principal: Amount,
    /// Owed after this payment.
    pub balance: Amount,
}

/// Amortizes `owed` (positive) with payments from `first`, at most
/// `count` of them; the last one pays off what is left.
pub fn amortize(owed: Amount, first: NaiveDate, terms: &LoanTerms, count: i32) -> Vec<Installment> {
    let i = terms.periodic_rate();
    let mut balance = owed;
    let mut out = Vec::new();
    for k in 0..count.clamp(0, 2400) {
        if balance <= Amount::ZERO {
            break;
        }
        let Some(date) = terms.frequency.occurrence(first, k) else { break };
        let interest = cents(balance.to_f64() * i).max(Amount::ZERO);
        let last = k == count - 1;
        let mut principal = if last { balance } else { terms.payment - interest };
        if principal > balance {
            principal = balance;
        }
        balance -= principal;
        out.push(Installment { n: k + 1, date, payment: principal + interest, interest, principal, balance });
    }
    out
}

/// Where a loan stands.
#[derive(Debug, Clone)]
pub struct LoanStatus {
    pub terms: LoanTerms,
    /// Amount borrowed (or lent), positive.
    pub principal: Amount,
    /// Owed today, positive.
    pub owed: Amount,
    /// The original plan, from the loan date.
    pub plan: Vec<Installment>,
    /// Payments still to make, from what is owed today.
    pub remaining: Vec<Installment>,
    /// The series paying the loan, if any.
    pub series: Option<i32>,
}

impl LoanStatus {
    pub fn interest_planned(&self) -> Amount {
        self.plan.iter().map(|p| p.interest).sum()
    }
    pub fn interest_left(&self) -> Amount {
        self.remaining.iter().map(|p| p.interest).sum()
    }
    pub fn payoff(&self) -> Option<NaiveDate> {
        self.remaining.last().map(|p| p.date)
    }
}

/// What a new loan needs.
#[derive(Debug, Clone, PartialEq)]
pub struct LoanInput {
    pub name: String,
    /// Payee of the payments.
    pub lender: String,
    pub principal: Amount,
    /// Date the money was borrowed.
    pub start: NaiveDate,
    pub first_payment: NaiveDate,
    pub terms: LoanTerms,
    /// Account the payments come from; creates the payment series.
    pub pay_from: Option<AccountId>,
}

impl Book {
    /// The series whose payments go to loan `acct`.
    pub fn loan_series(&self, acct: AccountId) -> Option<i32> {
        self.scheduled
            .iter()
            .filter(|s| !s.finished)
            .chain(self.scheduled.iter().filter(|s| s.finished))
            .find(|s| s.template.transfer == Some(acct) || s.template.splits.iter().any(|l| l.transfer == Some(acct)))
            .map(|s| s.id)
    }

    /// Plan and progress of loan `acct` on `today`.
    pub fn loan_status(&self, acct: AccountId, today: NaiveDate) -> Option<LoanStatus> {
        let a = self.account(acct)?;
        let terms = a.loan.clone()?;
        // A loan owed has a negative balance; one lent, a positive one.
        let principal = owed_side(&terms, a.opening_balance);
        let owed = owed_side(&terms, self.balance_on(acct, today));
        let series = self.loan_series(acct);
        let s = series.and_then(|id| self.scheduled.iter().find(|s| s.id == id));
        let opened = a.opened.unwrap_or(today);
        let first = s.and_then(|s| s.start).or_else(|| terms.frequency.occurrence(opened, 1)).unwrap_or(opened);
        let plan = amortize(principal, first, &terms, terms.payments);
        // Payments left: those of the series not yet made, or the planned
        // ones after today.
        let (next_date, left) = match s {
            Some(s) if !s.finished => (s.next_date.unwrap_or(today), s.remaining().unwrap_or(terms.payments - s.next_index)),
            Some(_) => (today, 0),
            None => {
                let done = plan.iter().filter(|p| p.date <= today).count() as i32;
                (plan.get(done as usize).map_or(today, |p| p.date), terms.payments - done)
            }
        };
        let remaining = amortize(owed, next_date, &terms, left.max(if owed.is_zero() { 0 } else { 1 }));
        Some(LoanStatus { terms, principal, owed, plan, remaining, series })
    }

    /// Splits the next payment of a loan series into principal and
    /// interest, from what is owed on its date. `None` when `input` does
    /// not pay a loan.
    pub(crate) fn split_loan_payment(&self, input: &mut TxnInput) -> Option<()> {
        let (pi, loan) = input.lines.iter().enumerate().find_map(|(i, l)| match l.target {
            Target::Transfer(a) if self.account(a).is_some_and(|a| a.loan.is_some()) => Some((i, a)),
            _ => None,
        })?;
        let terms = self.account(loan)?.loan.clone()?;
        let ii = input
            .lines
            .iter()
            .position(|l| matches!(l.target, Target::Category(c) if Some(c) == terms.interest_category))
            .or_else(|| input.lines.iter().enumerate().position(|(i, l)| i != pi && matches!(l.target, Target::Category(_))))?;
        // Owed before this payment (the day before it).
        let before = input.date.pred_opt().unwrap_or(input.date);
        let owed = owed_side(&terms, self.balance_on(loan, before));
        // Payments leave the paying account for a loan owed, arrive for one lent.
        let flow = |a: Amount| if terms.lent { a } else { -a };
        let total = flow(input.lines[pi].amount + input.lines[ii].amount).max(Amount::ZERO);
        let interest = cents(owed.to_f64() * terms.periodic_rate()).max(Amount::ZERO).min(total);
        let principal = (total - interest).min(owed).max(Amount::ZERO);
        input.lines[pi].amount = flow(principal);
        input.lines[ii].amount = flow(interest);
        Some(())
    }

    /// Creates a loan account with its terms and, when `pay_from` is set,
    /// the series of payments (Money's loan wizard). Returns the account
    /// and the series.
    pub fn add_loan(&mut self, input: &LoanInput) -> EditResult<(AccountId, Option<i32>)> {
        if input.principal.is_negative() || input.principal.is_zero() {
            return Err(EditError::Invalid("enter the amount borrowed".into()));
        }
        if input.terms.payments <= 0 {
            return Err(EditError::Invalid("enter the number of payments".into()));
        }
        if input.terms.rate > 0.0 && input.terms.interest_category.is_none() {
            return Err(EditError::Invalid("choose the category of the interest".into()));
        }
        if input.first_payment < input.start {
            return Err(EditError::Invalid("the first payment is before the loan date".into()));
        }
        let kind = if input.terms.lent { AccountKind::Asset } else { AccountKind::Loan };
        let mut acct = AccountInput::new(&input.name, kind);
        acct.opening_balance = if input.terms.lent { input.principal } else { -input.principal };
        acct.opened = Some(input.start);
        let id = self.add_account(&acct)?;
        let i = self.acct_idx[&id];
        self.accounts[i].loan = Some(input.terms.clone());
        let series = match input.pay_from {
            Some(from) => Some(self.add_scheduled(&loan_series_input(self.info.lcid, from, id, &input.lender, input.first_payment, &input.terms))?),
            None => None,
        };
        Ok((id, series))
    }

    /// Changes the terms of loan `acct` (and its payment series: amount and
    /// number of payments).
    pub fn update_loan(&mut self, acct: AccountId, principal: Amount, start: NaiveDate, terms: &LoanTerms) -> EditResult<()> {
        if terms.payments <= 0 {
            return Err(EditError::Invalid("enter the number of payments".into()));
        }
        let a = self.account(acct).ok_or(EditError::UnknownAccount)?;
        let mut input = AccountInput::from_account(a);
        input.opening_balance = if terms.lent { principal } else { -principal };
        input.opened = Some(start);
        self.update_account(acct, &input)?;
        let i = self.acct_idx[&acct];
        self.accounts[i].loan = Some(terms.clone());
        if let Some(sid) = self.loan_series(acct) {
            let mut s = self.schedule_input(sid)?;
            let fresh = loan_series_input(self.info.lcid, s.txn.account, acct, &s.txn.payee, s.start, terms);
            // Keep the series' own lines (fees…), with the new payment.
            if let Some(l) = s.txn.lines.iter_mut().find(|l| l.target == Target::Transfer(acct)) {
                l.amount = fresh.txn.lines[0].amount;
            } else {
                s.txn = fresh.txn;
            }
            if let Some(c) = terms.interest_category
                && let Some(l) = s.txn.lines.iter_mut().find(|l| matches!(l.target, Target::Category(_)))
            {
                l.target = Target::Category(c);
            }
            s.end = ScheduleEnd::AfterCount(terms.payments);
            self.update_scheduled(sid, &s)?;
        }
        Ok(())
    }
}

/// What is owed on a loan with this account balance (positive).
fn owed_side(terms: &LoanTerms, balance: Amount) -> Amount {
    (if terms.lent { balance } else { -balance }).max(Amount::ZERO)
}

/// The payment series of a loan as Money's wizard makes it: the whole
/// payment on the principal line, 0 on the interest line.
fn loan_series_input(lcid: Option<i32>, from: AccountId, loan: AccountId, lender: &str, first: NaiveDate, terms: &LoanTerms) -> ScheduleInput {
    // Money's line memos, in the file's language.
    let (principal, interest) = if lcid.is_some_and(|l| l & 0x3FF == 0x0C) { ("Capital", "Intérêts") } else { ("Principal", "Interest") };
    let mut txn = TxnInput::new(from, first, Amount::ZERO);
    txn.payee = lender.trim().to_string();
    let payment = if terms.lent { terms.payment } else { -terms.payment };
    txn.lines.push(LineInput { target: Target::Transfer(loan), amount: payment, memo: principal.into() });
    if let Some(c) = terms.interest_category {
        txn.lines.push(LineInput { target: Target::Category(c), amount: Amount::ZERO, memo: interest.into() });
    }
    ScheduleInput { txn, frequency: terms.frequency, start: first, end: ScheduleEnd::AfterCount(terms.payments), auto_enter: None }
}
