//! Headless UI tests: the real app driven through simulated input events
//! (egui_kittest) — no window, no desktop automation.
//!
//! Set `MR_TEST_SHOTS=<dir>` to also save rendered screenshots.

use std::path::{Path, PathBuf};

use eframe::egui::accesskit::Role;
use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use mny_model::performance::open_positions;
use mny_model::reconcile::Reconciliation;
use mny_model::{AccountInput, AccountKind, Amount, Book, CategoryKind, NaiveDate, Target, TxnInput};
use moneyrebuilt::app::MoneyApp;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mr-ui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn save(book: &Book, dir: &Path) -> PathBuf {
    let path = dir.join("test.mrb");
    mny_model::store::save(book, &path, None).unwrap();
    path
}

/// A French book with a checking account (1 000 €) and a savings account.
fn two_accounts() -> Book {
    let mut b = Book::new_empty(0x040C);
    let mut chk = AccountInput::new("Compte courant", AccountKind::Bank);
    chk.opening_balance = Amount::from_units(1000);
    b.add_account(&chk).unwrap();
    b.add_account(&AccountInput::new("Livret A", AccountKind::Bank)).unwrap();
    b
}

fn harness(path: &Path) -> Harness<'static, MoneyApp> {
    // English for every test (the language is process-wide).
    unsafe { std::env::set_var("MR_LANG", "en") };
    let path = path.to_path_buf();
    // The app relies on system fonts for a few symbols; the harness only has egui's.
    let mut h = Harness::builder().with_size(egui::vec2(1360.0, 860.0)).allow_missing_glyphs().build_eframe(move |cc| {
        let mut app = MoneyApp::new(cc, Some(path));
        app.set_language(moneyrebuilt::i18n::Lang::En);
        app
    });
    h.run();
    h
}

fn shot(h: &mut Harness<'_, MoneyApp>, name: &str) {
    let Ok(dir) = std::env::var("MR_TEST_SHOTS") else { return };
    match h.render() {
        Ok(img) => img.save(Path::new(&dir).join(format!("{name}.png"))).unwrap(),
        Err(e) => eprintln!("render failed: {e}"),
    }
}

/// Focuses the field named `label`, replaces its text and lets the UI settle.
fn fill(h: &mut Harness<'_, MoneyApp>, label: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, label).focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_role_and_label(Role::TextInput, label).type_text(text);
    h.run();
}

fn click(h: &mut Harness<'_, MoneyApp>, label: &str) {
    // The interactive widget, not a caption with the same text.
    let node = h
        .get_all_by_label(label)
        .find(|n| !matches!(n.accesskit_node().role(), Role::Label | Role::TextRun))
        .unwrap_or_else(|| panic!("no clickable {label:?}"));
    node.click();
    h.run();
}

/// Opens a searchable picker, searches and takes the first match.
fn pick(h: &mut Harness<'_, MoneyApp>, label: &str, search: &str) {
    click(h, label);
    let field = format!("Search {}", label.to_lowercase());
    h.get_by_label(&field).type_text(search);
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

/// Current text of the input named `label`.
fn field(h: &Harness<'_, MoneyApp>, label: &str) -> Option<String> {
    h.get_by_role_and_label(Role::TextInput, label).value()
}

fn book<'h>(h: &'h Harness<'_, MoneyApp>) -> &'h Book {
    &h.state().doc().expect("a document is open").book
}

fn cat(b: &Book, path: &str) -> i32 {
    b.category_from_path(path).unwrap_or_else(|| panic!("category {path}"))
}

#[test]
fn create_first_account_from_an_empty_file() {
    let dir = temp_dir("first");
    let path = save(&Book::new_empty(0x040C), &dir);
    let mut h = harness(&path);
    h.get_all_by_label("+ New account").next().unwrap().click();
    h.run();
    fill(&mut h, "Account name", "Compte courant");
    fill(&mut h, "Opening balance", "1 250,40");
    shot(&mut h, "account_dialog");
    click(&mut h, "Create account");
    let b = book(&h);
    assert_eq!(b.accounts().len(), 1);
    assert_eq!(b.accounts()[0].name, "Compte courant");
    assert_eq!(b.balance(b.accounts()[0].id), Amount(12_504_000));
    // The new account's register is shown.
    assert!(h.query_by_role_and_label(Role::TextInput, "Payee").is_some(), "register form is visible");
    drop(h);
    let saved = mny_model::store::load(&path, None).unwrap();
    assert_eq!(saved.accounts().len(), 1, "saved on close");
}

#[test]
fn enter_payment_with_category_then_autocomplete() {
    let dir = temp_dir("entry");
    let path = save(&two_accounts(), &dir);
    let mut h = harness(&path);
    click(&mut h, "Compte courant");
    fill(&mut h, "Payee", "Boulangerie Paul");
    fill(&mut h, "Amount", "12,50");
    pick(&mut h, "Category", "courses");
    shot(&mut h, "payment_form");
    click(&mut h, "Enter");
    {
        let b = book(&h);
        assert_eq!(b.transactions().len(), 1);
        let t = &b.transactions()[0];
        assert_eq!(t.amount, Amount(-125_000));
        assert_eq!(t.category, Some(cat(b, "Alimentation : Courses")));
        assert_eq!(b.payee_name(t.payee), "Boulangerie Paul");
        assert_eq!(b.balance(t.account), Amount::from_units(1000) - Amount(125_000));
    }
    // AutoComplete: typing the start of a known payee and Enter fills the rest.
    fill(&mut h, "Payee", "boul");
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(field(&h, "Payee").as_deref(), Some("Boulangerie Paul"));
    assert_eq!(field(&h, "Amount").as_deref(), Some("12,50"));
    fill(&mut h, "Amount", "8,20");
    click(&mut h, "Enter");
    let b = book(&h);
    assert_eq!(b.transactions().len(), 2);
    assert!(b.transactions().iter().all(|t| t.category == Some(cat(b, "Alimentation : Courses"))));
    assert_eq!(b.transactions().iter().map(|t| t.amount).sum::<Amount>(), Amount(-207_000));
    shot(&mut h, "register_after_entries");
}

#[test]
fn transfer_split_edit_delete_and_undo() {
    let dir = temp_dir("transfer");
    let path = save(&two_accounts(), &dir);
    let mut h = harness(&path);
    click(&mut h, "Compte courant");

    // Transfer 200 to the savings account.
    click(&mut h, "Transfer");
    fill(&mut h, "Amount", "200");
    click(&mut h, "Enter");
    let (chk, sav) = {
        let b = book(&h);
        let chk = b.accounts().iter().find(|a| a.name == "Compte courant").unwrap().id;
        let sav = b.accounts().iter().find(|a| a.name == "Livret A").unwrap().id;
        assert_eq!(b.balance(chk), Amount::from_units(800));
        assert_eq!(b.balance(sav), Amount::from_units(200));
        (chk, sav)
    };

    // A split payment: 60 of groceries + 40 of fuel.
    click(&mut h, "Payment");
    fill(&mut h, "Payee", "Hypermarché");
    click(&mut h, "Split…");
    pick(&mut h, "Line 1 category", "courses");
    fill(&mut h, "Line 1 amount", "60");
    pick(&mut h, "Line 2 category", "carburant");
    fill(&mut h, "Line 2 amount", "40");
    shot(&mut h, "split_form");
    click(&mut h, "Enter");
    {
        let b = book(&h);
        let t = b.transactions().iter().find(|t| t.is_split()).expect("split entered");
        assert_eq!(t.amount, Amount::from_units(-100));
        assert_eq!(t.splits.len(), 2);
        assert_eq!(t.splits[1].category, Some(cat(b, "Transports : Carburant")));
        assert_eq!(b.balance(chk), Amount::from_units(700));
    }

    // Edit the transfer from the savings register: 200 → 250.
    click(&mut h, "Livret A");
    let tid = book(&h).transactions().iter().find(|t| t.account == sav).unwrap().id;
    // Select the row through the table (the category cell names the other account).
    h.get_by_label_contains("Transfer from Compte courant").click();
    h.run();
    assert_eq!(field(&h, "Amount").as_deref(), Some("200,00"));
    fill(&mut h, "Amount", "250");
    click(&mut h, "Save changes");
    {
        let b = book(&h);
        assert_eq!(b.balance(sav), Amount::from_units(250));
        assert_eq!(b.balance(chk), Amount::from_units(650));
        assert!(b.txn(tid).is_some(), "the edited leg keeps its id");
    }

    // Undo restores 200, redo 250.
    click(&mut h, "↶");
    assert_eq!(book(&h).balance(sav), Amount::from_units(200));
    click(&mut h, "↷");
    assert_eq!(book(&h).balance(sav), Amount::from_units(250));

    // Delete it: both legs disappear.
    h.get_by_label_contains("Transfer from Compte courant").click();
    h.run();
    click(&mut h, "🗑 Delete");
    {
        let b = book(&h);
        assert_eq!(b.balance(sav), Amount::ZERO);
        assert_eq!(b.balance(chk), Amount::from_units(900));
        assert!(!b.transactions().iter().any(|t| t.is_transfer()));
    }
    drop(h);
    let saved = mny_model::store::load(&path, None).unwrap();
    assert_eq!(saved.transactions().len(), 1, "only the split remains on disk");
}

/// A file "dropped" on the window.
#[derive(Debug)]
struct Dropped(PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

fn drop_file(h: &mut Harness<'_, MoneyApp>, path: &Path) {
    h.input_mut().dropped_files.push(std::sync::Arc::new(Dropped(path.to_path_buf())));
    h.run();
}

#[test]
fn import_statement_dropped_on_a_register() {
    let dir = temp_dir("import");
    let path = save(&two_accounts(), &dir);
    let qif = dir.join("releve.qif");
    // Windows-1252, as many banks export: "Crêperie" with ê = 0xEA.
    let mut data = b"!Type:Bank\r\nD15/10/2026\r\nT-12.50\r\nPCr".to_vec();
    data.push(0xEA);
    data.extend_from_slice(b"perie\r\nLAlimentation:Restaurants\r\n^\r\nD17/10/2026\r\nT-200.00\r\nL[Livret A]\r\n^\r\n");
    std::fs::write(&qif, data).unwrap();
    let mut h = harness(&path);
    click(&mut h, "Compte courant");
    drop_file(&mut h, &qif);
    shot(&mut h, "import_preview");
    click(&mut h, "Import 2");
    {
        let b = book(&h);
        let chk = b.accounts().iter().find(|a| a.name == "Compte courant").unwrap().id;
        let sav = b.accounts().iter().find(|a| a.name == "Livret A").unwrap().id;
        assert_eq!(b.balance(chk), Amount::from_units(1000 - 200) - Amount(125_000));
        assert_eq!(b.balance(sav), Amount::from_units(200));
        let t = b.transactions().iter().find(|t| t.account == chk && t.amount == Amount(-125_000)).unwrap();
        assert_eq!(b.payee_name(t.payee), "Crêperie");
        assert_eq!(t.category, Some(cat(b, "Alimentation : Restaurants")));
    }
    // The same statement again: both entries are recognised.
    drop_file(&mut h, &qif);
    assert!(h.query_by_label("Import 0").is_some(), "duplicates are unticked");
    click(&mut h, "Cancel");
    assert_eq!(book(&h).transactions().len(), 3);
}

#[test]
fn bills_record_and_skip() {
    let dir = temp_dir("bills");
    let mut b = two_accounts();
    let chk = b.accounts()[0].id;
    let today = chrono::Local::now().date_naive();
    let mut rent = TxnInput::new(chk, today, Amount::from_units(-650));
    rent.payee = "Agence du Centre".into();
    rent.target = Target::Category(cat(&b, "Logement : Loyer"));
    b.add_scheduled(&mny_model::ScheduleInput {
        txn: rent,
        frequency: mny_model::Frequency::MONTHLY,
        start: today,
        end: mny_model::ScheduleEnd::Never,
        auto_enter: None,
    })
    .unwrap();
    let path = save(&b, &dir);
    let mut h = harness(&path);
    // The bill is due today: the reminders open first.
    assert!(h.query_by_label("🔔 Bills due").is_some());
    click(&mut h, "Close");
    click(&mut h, "Bills & deposits");
    shot(&mut h, "bills");
    click(&mut h, "✔ Pay");
    shot(&mut h, "bill_record_dialog");
    click(&mut h, "Record");
    {
        let b = book(&h);
        assert_eq!(b.transactions().len(), 1);
        assert_eq!(b.balance(chk), Amount::from_units(350));
        assert_eq!(b.scheduled()[0].next_index, 1);
        assert_eq!(b.scheduled()[0].next_date, Some(mny_model::report::add_months(today, 1)));
    }
    click(&mut h, "Skip");
    assert_eq!(book(&h).scheduled()[0].next_index, 2);
    assert_eq!(book(&h).transactions().len(), 1);
}

#[test]
fn cash_flow_forecast_warns_before_an_overdraft() {
    let dir = temp_dir("forecast");
    let mut b = two_accounts();
    let chk = b.accounts()[0].id;
    let today = chrono::Local::now().date_naive();
    let mut tax = TxnInput::new(chk, today + chrono::Duration::days(10), Amount::from_units(-1200));
    tax.payee = "Impôts".into();
    b.add_scheduled(&mny_model::ScheduleInput {
        txn: tax.clone(),
        frequency: mny_model::Frequency::MONTHLY,
        start: tax.date,
        end: mny_model::ScheduleEnd::AfterCount(1),
        auto_enter: None,
    })
    .unwrap();
    let path = save(&b, &dir);
    let mut h = harness(&path);
    click(&mut h, "Forecast");
    shot(&mut h, "forecast");
    assert!(h.query_by_label("Cash-flow forecast").is_some());
    assert!(h.query_by_label_contains("The balance goes below zero on").is_some(), "overdraft warning");
    assert!(h.query_by_label("Impôts").is_some(), "the bill is listed");
    // A longer horizon still shows it; the savings account alone has nothing.
    click(&mut h, "Horizon");
    click(&mut h, "12 months");
    assert!(h.query_by_label("Impôts").is_some());
    // The combo, not the sidebar item of the same name.
    h.get_by_role_and_label(Role::ComboBox, "Accounts").click();
    h.run();
    // The popup entry (the sidebar lists the account too).
    h.get_all_by_label("Livret A").rfind(|n| !matches!(n.accesskit_node().role(), Role::Label | Role::TextRun)).unwrap().click();
    h.run();
    assert!(h.query_by_label("Nothing is scheduled in this period.").is_some());
    assert!(h.query_by_label_contains("The balance goes below zero on").is_none());
}

#[test]
fn reminders_and_automatic_entries_when_a_file_opens() {
    let dir = temp_dir("reminders");
    let mut b = two_accounts();
    let chk = b.accounts()[0].id;
    let today = chrono::Local::now().date_naive();
    let add = |b: &mut Book, payee: &str, units: i64, start: chrono::NaiveDate, auto_enter: Option<u32>| {
        let mut t = TxnInput::new(chk, start, Amount::from_units(units));
        t.payee = payee.into();
        b.add_scheduled(&mny_model::ScheduleInput {
            txn: t,
            frequency: mny_model::Frequency::MONTHLY,
            start,
            end: mny_model::ScheduleEnd::Never,
            auto_enter,
        })
        .unwrap();
    };
    // Salary entered automatically on the day: two occurrences have passed.
    add(&mut b, "Salaire", 1500, today - chrono::Duration::days(40), Some(0));
    // Rent due in two days, paid by hand.
    add(&mut b, "Loyer", -650, today + chrono::Duration::days(2), None);
    let path = save(&b, &dir);
    let mut h = harness(&path);
    shot(&mut h, "reminders");
    {
        let b = book(&h);
        assert_eq!(b.transactions().len(), 2, "salaries entered automatically");
        assert_eq!(b.balance(chk), Amount::from_units(1000 + 3000));
    }
    assert!(h.query_by_label("🔔 Bills due").is_some(), "reminders shown");
    // Only the rent is due (the next salary is not).
    assert_eq!(h.get_all_by_label("✔ Pay").count(), 1);
    assert!(h.query_by_label("✔ Receive").is_none());
    click(&mut h, "✔ Pay");
    {
        let b = book(&h);
        assert_eq!(b.transactions().len(), 3);
        assert!(b.transactions().iter().any(|t| t.date == today + chrono::Duration::days(2) && t.amount == Amount::from_units(-650)));
    }
    assert!(h.query_by_label("Nothing is due. You're up to date.").is_some());
    click(&mut h, "Close");
    assert!(h.query_by_label("🔔 Bills due").is_none());
    // The bills screen shows the setting and reopens the reminders.
    click(&mut h, "Bills & deposits");
    assert!(h.query_by_label_contains("· automatic").is_some());
    click(&mut h, "🔔 Reminders");
    assert!(h.query_by_label("🔔 Bills due").is_some());
}

#[test]
fn find_and_replace_across_accounts() {
    let dir = temp_dir("search");
    let mut b = two_accounts();
    let (chk, sav) = (b.accounts()[0].id, b.accounts()[1].id);
    let restaurants = cat(&b, "Alimentation : Restaurants");
    let today = chrono::Local::now().date_naive();
    for (acct, payee, units) in [(chk, "Carrefour", -45), (sav, "Carrefour Market", -30), (chk, "Boulangerie", -5)] {
        let mut t = TxnInput::new(acct, today, Amount::from_units(units));
        t.payee = payee.into();
        t.target = Target::Category(restaurants);
        b.add_transaction(&t).unwrap();
    }
    let path = save(&b, &dir);
    let mut h = harness(&path);
    click(&mut h, "Find & replace");
    assert!(h.query_by_label("3 transactions found").is_some());
    fill(&mut h, "Search text", "carrefour");
    assert!(h.query_by_label("2 transactions found").is_some(), "found in both accounts");
    click(&mut h, "Select all");
    pick(&mut h, "New category", "Courses");
    shot(&mut h, "search");
    click(&mut h, "Apply to 2");
    {
        let b = book(&h);
        let courses = cat(b, "Alimentation : Courses");
        let by = |p: &str| b.transactions().iter().find(|t| b.payee_name(t.payee) == p).unwrap().category;
        assert_eq!(by("Carrefour"), Some(courses));
        assert_eq!(by("Carrefour Market"), Some(courses));
        assert_eq!(by("Boulangerie"), Some(restaurants));
    }
    // One undo step restores both.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(book(&h).transactions().iter().all(|t| t.category == Some(restaurants)));
    // Jump to a result in its register.
    let first = h.get_all_by_label("Show in register").next().unwrap();
    first.click();
    h.run();
    assert!(h.query_by_role_and_label(Role::TextInput, "Payee").is_some(), "register form is visible");
    assert_eq!(field(&h, "Payee").as_deref(), Some("Carrefour"));
}

#[test]
fn report_category_shows_its_transactions() {
    let dir = temp_dir("report_detail");
    let mut b = two_accounts();
    let (chk, sav) = (b.accounts()[0].id, b.accounts()[1].id);
    let today = chrono::Local::now().date_naive();
    let lines = [
        ("Carrefour", -45, Target::Category(cat(&b, "Alimentation : Courses"))),
        ("Banque", -8, Target::Category(cat(&b, "Frais bancaires : Intérêts payés"))),
        ("Lidl", -30, Target::Category(cat(&b, "Alimentation : Courses"))),
        ("Épargne", -100, Target::Transfer(sav)),
        ("Pizzeria", -20, Target::Category(cat(&b, "Alimentation : Restaurants"))),
    ];
    for (payee, units, target) in lines {
        let mut t = TxnInput::new(chk, today, Amount::from_units(units));
        t.payee = payee.into();
        t.target = target;
        b.add_transaction(&t).unwrap();
    }
    let path = save(&b, &dir);
    let mut h = harness(&path);
    click(&mut h, "Reports");
    assert!(h.query_by_label("Click a category to see its transactions.").is_some());
    shot(&mut h, "report_chart");
    // A category of the chart: its three lines, the subcategory of each.
    click(&mut h, "Alimentation");
    assert!(h.query_all_by_label_contains("3 line(s)").next().is_some());
    for payee in ["Carrefour", "Lidl", "Pizzeria"] {
        assert!(h.query_by_label(payee).is_some(), "{payee}");
    }
    assert!(h.query_by_label("Banque").is_none() && h.query_by_label("Épargne").is_none(), "other categories and transfers left out");
    assert!(h.query_by_label("Restaurants").is_some(), "subcategories, without the parent repeated");
    assert_eq!(h.query_all_by_label("Courses").count(), 2);
    assert!(h.query_all_by_label_contains("95,00").next().is_some(), "the total");
    shot(&mut h, "report_detail");
    // Back to the chart, then to a transaction in its register.
    click(&mut h, "← All categories");
    assert!(h.query_by_label("Click a category to see its transactions.").is_some());
    click(&mut h, "Alimentation");
    h.get_all_by_label("Show in register").next().unwrap().click();
    h.run();
    assert_eq!(field(&h, "Payee").as_deref(), Some("Pizzeria"), "newest first");
}

#[test]
fn create_a_loan_and_record_a_payment() {
    let dir = temp_dir("loan");
    let path = save(&two_accounts(), &dir);
    let mut h = harness(&path);
    click(&mut h, "Accounts");
    click(&mut h, "+ New loan");
    fill(&mut h, "Account name", "Crédit auto");
    fill(&mut h, "Lender", "Banque Auto");
    fill(&mut h, "Amount borrowed", "12000");
    fill(&mut h, "Interest rate", "4,95");
    fill(&mut h, "Number of payments", "36");
    assert!(h.query_by_label_contains("359,38").is_some(), "the payment is computed");
    shot(&mut h, "loan_dialog");
    click(&mut h, "Create the loan");
    let (loan, chk) = {
        let b = book(&h);
        let a = b.accounts().iter().find(|a| a.name == "Crédit auto").unwrap();
        let t = a.loan.as_ref().unwrap();
        assert_eq!(t.payment, Amount(3_593_800));
        assert_eq!(t.interest_category, Some(cat(b, "Frais bancaires : Intérêts payés")));
        assert_eq!(b.balance(a.id), Amount::from_units(-12000));
        (a.id, b.accounts()[0].id)
    };
    // The loan screen opens.
    assert!(h.query_by_label("Owed today").is_some());
    assert!(h.query_by_label("36 payments left").is_some());
    shot(&mut h, "loan");
    // The first payment, recorded from the bills: principal and interest.
    click(&mut h, "Bills & deposits");
    click(&mut h, "✔ Pay");
    click(&mut h, "Record");
    let b = book(&h);
    assert_eq!(b.balance(loan), Amount::from_units(-12000) + Amount(3_098_800));
    assert_eq!(b.balance(chk), Amount::from_units(1000) - Amount(3_593_800));
    let paid = b.transactions().iter().find(|t| t.account == chk).unwrap();
    assert_eq!(paid.splits.iter().map(|s| s.amount).collect::<Vec<_>>(), vec![Amount(-3_098_800), Amount(-495_000)]);
}

#[test]
fn investment_performance() {
    use mny_model::InvestAction::{Buy, Dividend, ReinvestDividend, Sell};
    let dir = temp_dir("performance");
    let mut b = two_accounts();
    let inv = b.add_account(&AccountInput::new("PEA", AccountKind::Investment)).unwrap();
    let sec = b.add_security("Air Liquide", "AI").unwrap();
    let d = |y, m, dd| chrono::NaiveDate::from_ymd_opt(y, m, dd).unwrap();
    for (date, action, qty, price, fee) in [
        (d(2020, 1, 1), Buy, 10.0, 100.0, 10),
        (d(2021, 1, 1), Buy, 10.0, 120.0, 10),
        (d(2021, 6, 30), Dividend, 1.0, 50.0, 0),
        (d(2022, 1, 1), Sell, 15.0, 150.0, 10),
        (d(2022, 6, 30), ReinvestDividend, 1.0, 130.0, 0),
    ] {
        let amount = (action == Dividend).then(|| Amount::from_units(50));
        let t = mny_model::TradeInput {
            account: inv,
            date,
            security: sec,
            action,
            quantity: qty,
            price,
            commission: Amount::from_units(fee),
            amount,
            category: None,
            memo: String::new(),
        };
        b.add_trade(&t).unwrap();
    }
    b.set_price(sec, d(2023, 1, 1), 160.0).unwrap();
    let path = save(&b, &dir);
    let mut h = harness(&path);
    click(&mut h, "Performance");
    // Totals: 960 value, 225 unrealized, 625 realized, 180 income.
    for v in ["960,00", "225,00", "625,00", "180,00"] {
        assert!(h.query_all_by_label_contains(v).next().is_some(), "{v}");
    }
    click(&mut h, "Air Liquide");
    assert!(h.query_by_label("Lots held (oldest sold first)").is_some());
    // The sale: 2 240 received for 1 615 of lots.
    assert!(h.query_all_by_label_contains("615,00").next().is_some());
    shot(&mut h, "performance");
}

#[test]
fn budget_plan_and_categories() {
    let dir = temp_dir("budget");
    let path = save(&two_accounts(), &dir);
    let mut h = harness(&path);

    // A new subcategory.
    click(&mut h, "Categories");
    let food = cat(book(&h), "Alimentation");
    let n = book(&h).categories().len();
    h.get_all_by_label("+").find(|_| true).unwrap(); // the "add subcategory" buttons exist
    click(&mut h, "+ New category");
    fill(&mut h, "Name", "Animaux");
    click(&mut h, "Add");
    assert_eq!(book(&h).categories().len(), n + 1);
    assert!(book(&h).categories().iter().any(|c| c.name == "Animaux" && c.kind == CategoryKind::Expense));
    let _ = food;

    // A budget with one line.
    click(&mut h, "Budget");
    click(&mut h, "+ Create a budget");
    click(&mut h, "Create");
    pick(&mut h, "Add expense category", "courses");
    fill(&mut h, "Amount for Alimentation : Courses", "400");
    h.key_press(Key::Enter);
    h.run();
    shot(&mut h, "budget_plan");
    let b = book(&h);
    let bud = b.default_budget().expect("budget created and active");
    assert_eq!(bud.items.len(), 1);
    assert_eq!(bud.items[0].amount_per_period, Amount::from_units(-400));
}

#[test]
fn reconcile_against_a_statement() {
    let dir = temp_dir("reconcile");
    let mut b = two_accounts();
    let chk = b.accounts()[0].id;
    let day = chrono::Local::now().date_naive() - chrono::Duration::days(3);
    for (payee, units) in [("EDF", -80), ("Orange", -20), ("Pharmacie", -15)] {
        let mut t = TxnInput::new(chk, day, Amount::from_units(units));
        t.payee = payee.into();
        b.add_transaction(&t).unwrap();
    }
    let path = save(&b, &dir);
    let mut h = harness(&path);
    click(&mut h, "Compte courant");
    click(&mut h, "⚖ Reconcile…");
    // The statement shows EDF and Orange only: 1 000 − 80 − 20.
    fill(&mut h, "Statement ending balance", "900");
    for payee in ["EDF", "Orange"] {
        h.get_all_by_label_contains("On statement").find(|n| n.accesskit_node().label().is_some_and(|l| l.ends_with(payee))).unwrap().click();
        h.run();
    }
    shot(&mut h, "reconcile");
    click(&mut h, "Finish");
    let b = book(&h);
    let status = |p: &str| b.transactions().iter().find(|t| b.payee_name(t.payee) == p).unwrap().status;
    assert_eq!(status("EDF"), mny_model::Status::Reconciled);
    assert_eq!(status("Orange"), mny_model::Status::Reconciled);
    assert_eq!(status("Pharmacie"), mny_model::Status::Uncleared);
}

/// Two accounts, with an 80 € EDF bill in checking already Reconciled.
fn reconciled_bill() -> Book {
    let mut b = two_accounts();
    let mut t = TxnInput::new(b.accounts()[0].id, chrono::Local::now().date_naive() - chrono::Duration::days(3), Amount::from_units(-80));
    t.payee = "EDF".into();
    let id = b.add_transaction(&t).unwrap();
    reconcile(&mut b, id);
    b
}

/// Reconciles one transaction the only way there is: a Reconciliation with
/// just it ticked, against a statement that matches, finished.
fn reconcile(b: &mut Book, id: i32) {
    let account = b.txn(id).unwrap().account;
    let mut r = Reconciliation::start(b, account, chrono::Local::now().date_naive(), Amount::ZERO);
    let open: Vec<i32> = r.open_items(b).map(|t| t.id).collect();
    for t in open {
        r.untick(t);
    }
    r.tick(b, id).unwrap();
    r.ending = r.cleared_total(b);
    r.finish(b).unwrap();
}

/// Whether a choice named `label` (not a caption) is on screen.
fn offered(h: &Harness<'_, MoneyApp>, label: &str) -> bool {
    h.query_all_by_label(label).any(|n| !matches!(n.accesskit_node().role(), Role::Label | Role::TextRun))
}

#[test]
fn only_finishing_a_reconciliation_marks_reconciled() {
    let dir = temp_dir("no_reconciled_choice");
    let mut b = reconciled_bill();
    let mut t = TxnInput::new(b.accounts()[0].id, chrono::Local::now().date_naive(), Amount::from_units(-20));
    t.payee = "Orange".into();
    b.add_transaction(&t).unwrap();
    let path = save(&b, &dir);
    let mut h = harness(&path);
    click(&mut h, "Compte courant");
    // A new transaction: Not cleared or Cleared only.
    click(&mut h, "Status");
    assert!(offered(&h, "Cleared"));
    assert!(!offered(&h, "Reconciled"), "the form doesn't offer Reconciled");
    h.key_press(Key::Escape);
    h.run();
    // A Reconciled one still shows its status.
    h.get_all_by_label("EDF").next().unwrap().click();
    h.run();
    click(&mut h, "Status");
    assert!(offered(&h, "Reconciled"));
    h.key_press(Key::Escape);
    h.run();
    // Find & replace doesn't offer it as a bulk status either.
    click(&mut h, "Find & replace");
    click(&mut h, "Select all");
    click(&mut h, "Bulk change");
    click(&mut h, "Mark as");
    click(&mut h, "New status");
    assert!(offered(&h, "Cleared"));
    assert!(!offered(&h, "Reconciled"), "bulk change doesn't offer Reconciled");
}

#[test]
fn unreconcile_from_the_register_context_menu() {
    let dir = temp_dir("unreconcile");
    let path = save(&reconciled_bill(), &dir);
    let mut h = harness(&path);
    click(&mut h, "Compte courant");
    h.get_all_by_label("EDF").next().unwrap().click_secondary();
    h.run();
    click(&mut h, "Unreconcile…");
    assert!(h.query_by_label("Unreconcile this transaction?").is_some(), "asks for confirmation");
    shot(&mut h, "unreconcile_confirm");
    click(&mut h, "Unreconcile");
    let status = |h: &Harness<'_, MoneyApp>| book(h).transactions()[0].status;
    assert_eq!(status(&h), mny_model::Status::Cleared);
    // Undoable like any other edit.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(status(&h), mny_model::Status::Reconciled);
}

#[test]
fn a_refused_edit_offers_unreconcile_and_edit() {
    let dir = temp_dir("unreconcile_edit");
    let path = save(&reconciled_bill(), &dir);
    let mut h = harness(&path);
    click(&mut h, "Compte courant");
    h.get_all_by_label("EDF").next().unwrap().click();
    h.run();
    assert_eq!(field(&h, "Amount").as_deref(), Some("80,00"));
    fill(&mut h, "Amount", "85");
    click(&mut h, "Save changes");
    assert!(h.query_by_label("Unreconcile and edit?").is_some(), "the refusal is explained");
    assert_eq!(book(&h).transactions()[0].amount, Amount::from_units(-80), "nothing changed yet");
    shot(&mut h, "unreconcile_and_edit");
    click(&mut h, "Unreconcile and save");
    let t = &book(&h).transactions()[0];
    assert_eq!(t.amount, Amount::from_units(-85));
    assert_eq!(t.status, mny_model::Status::Cleared);
}

#[test]
fn buy_and_sell_in_an_investment_account() {
    let dir = temp_dir("invest");
    let mut b = two_accounts();
    let pea = b.add_account(&AccountInput::new("PEA", AccountKind::Investment)).unwrap();
    let cash = b.investment_cash(pea).expect("cash account created with it");
    let chk = b.accounts()[0].id;
    let mut t = TxnInput::new(chk, chrono::Local::now().date_naive(), Amount::from_units(-500));
    t.target = Target::Transfer(cash);
    b.add_transaction(&t).unwrap();
    let path = save(&b, &dir);
    let mut h = harness(&path);
    click(&mut h, "PEA");
    click(&mut h, "+ Investment entry…");
    fill(&mut h, "New security name", "Air Liquide");
    fill(&mut h, "Quantity", "2");
    fill(&mut h, "Price per share", "150,50");
    fill(&mut h, "Commission", "1");
    shot(&mut h, "trade_dialog");
    click(&mut h, "Enter");
    {
        let b = book(&h);
        let held = open_positions(b, pea, NaiveDate::MAX);
        assert_eq!(held.len(), 1);
        assert!((held[0].quantity - 2.0).abs() < 1e-9);
        assert_eq!(b.balance(cash), Amount::from_units(500 - 302)); // 2 × 150,50 + 1
        assert_eq!(b.account_value(pea, NaiveDate::MAX), Amount::from_units(301) + Amount::from_units(198));
    }
    // Sell one share at 160.
    click(&mut h, "+ Investment entry…");
    click(&mut h, "Action");
    click(&mut h, "Sell");
    click(&mut h, "Security");
    click(&mut h, "Air Liquide");
    fill(&mut h, "Quantity", "1");
    fill(&mut h, "Price per share", "160");
    click(&mut h, "Enter");
    let b = book(&h);
    assert!((open_positions(b, pea, NaiveDate::MAX)[0].quantity - 1.0).abs() < 1e-9);
    assert_eq!(b.balance(cash), Amount::from_units(198 + 160));
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn edit_a_money_file_in_place() {
    let sample = std::path::Path::new(r"C:\Program Files (x86)\Microsoft Money 2005\sample.mny");
    let dir = temp_dir("mny-direct");
    let path = dir.join("money.mny");
    std::fs::copy(sample, &path).unwrap();
    let mut h = harness(&path);
    click(&mut h, "Edit this file…");
    shot(&mut h, "edit_money_dialog");
    click(&mut h, "Edit the file");
    assert!(h.state().doc().unwrap().is_money_direct());
    click(&mut h, "Compte courant");
    fill(&mut h, "Payee", "Écrit par MoneyRebuilt");
    fill(&mut h, "Amount", "42,10");
    click(&mut h, "Enter");
    shot(&mut h, "money_direct_register");
    drop(h); // saves pending changes

    // The Money file itself now holds the payment, and is structurally sound.
    let db = mny_jet::Database::open(&path, None).unwrap();
    assert!(db.verify().unwrap().is_empty());
    let book = mny_model::money::open(&db).unwrap();
    let t = book.transactions().iter().find(|t| book.payee_name(t.payee) == "Écrit par MoneyRebuilt").expect("payment written");
    assert_eq!(t.amount, Amount(-421_000));
    assert_eq!(t.account, 2);
    // A backup was taken before the first write.
    let backups = dir.join("money backups");
    assert!(std::fs::read_dir(&backups).unwrap().any(|e| e.unwrap().path().extension().is_some_and(|x| x == "mny")));
}

#[test]
fn transfer_form_offers_the_models_transfer_targets() {
    let mut b = two_accounts();
    let closed = b.add_account(&AccountInput::new("Ancien livret", AccountKind::Bank)).unwrap();
    b.set_account_closed(closed, true).unwrap();
    b.add_account(&AccountInput::new("PEA", AccountKind::Investment)).unwrap();
    let chk = b.accounts().iter().find(|a| a.name == "Compte courant").unwrap().id;
    let want: Vec<String> = b.transfer_targets(chk).iter().map(|a| a.name.clone()).collect();
    assert_eq!(want, ["Livret A", "PEA (Liquidités)"]);
    let names: Vec<String> = b.accounts().iter().map(|a| a.name.clone()).collect();

    let dir = temp_dir("transfer_targets");
    let path = save(&b, &dir);
    let mut h = harness(&path);
    click(&mut h, "Compte courant");
    click(&mut h, "Transfer");
    let count = |h: &Harness<'_, MoneyApp>, name: &str| h.query_all_by_label(name).count();
    let before: Vec<usize> = names.iter().map(|n| count(&h, n)).collect();
    h.get_by_role_and_label(Role::ComboBox, "To").click();
    h.run();
    // Opening the list adds one entry per target, and nothing else.
    let offered: Vec<&String> = names.iter().zip(&before).filter(|(n, b)| count(&h, n) > **b).map(|(n, _)| n).collect();
    assert_eq!(offered, want.iter().collect::<Vec<_>>());
}

/// The register's rows, top to bottom: the texts of the labels on each row
/// holding one of `payees` (rows are told apart by their height on screen).
fn register_rows(h: &Harness<'_, MoneyApp>, payees: &[&str]) -> Vec<Vec<String>> {
    let labels: Vec<(f64, String)> = h
        .get_all_by_role(Role::Label)
        .filter_map(|n| {
            let n = n.accesskit_node();
            Some((n.bounding_box()?.y0, n.label().or_else(|| n.value())?))
        })
        .collect();
    let mut rows: Vec<(f64, Vec<String>)> = labels
        .iter()
        .filter(|(_, text)| payees.contains(&text.as_str()))
        .map(|(y, _)| (*y, labels.iter().filter(|(y2, _)| (y2 - y).abs() < 2.0).map(|(_, t)| t.clone()).collect()))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, r)| r).collect()
}

#[test]
fn an_older_transaction_entered_while_the_register_is_open_lands_on_its_own_row() {
    let dir = temp_dir("older");
    let mut b = two_accounts();
    let chk = b.accounts()[0].id;
    let today = chrono::Local::now().date_naive();
    for (payee, days, units) in [("Alpha", 10, -100), ("Bravo", 5, -50)] {
        let mut t = TxnInput::new(chk, today - chrono::Duration::days(days), Amount::from_units(units));
        t.payee = payee.into();
        b.add_transaction(&t).unwrap();
    }
    let path = save(&b, &dir);
    let mut h = harness(&path);
    click(&mut h, "Compte courant");
    let payees = ["Older", "Alpha", "Bravo"];
    assert_eq!(register_rows(&h, &payees).len(), 2, "register shows the two entries");

    // Enter a transaction dated before the others: it sorts first in the book.
    let older = h.state().doc().unwrap().fmt.date(today - chrono::Duration::days(60));
    fill(&mut h, "Date", &older);
    fill(&mut h, "Payee", "Older");
    fill(&mut h, "Amount", "200");
    click(&mut h, "Enter");
    h.run();

    let rows = register_rows(&h, &payees);
    let payee_of = |row: &[String]| payees.iter().find(|p| row.iter().any(|t| t == *p)).copied();
    assert_eq!(rows.iter().map(|r| payee_of(r)).collect::<Vec<_>>(), [Some("Older"), Some("Alpha"), Some("Bravo")]);
    // Running balances follow the rows: 1 000 − 200, − 100, − 50.
    for (row, balance) in rows.iter().zip(["800,00", "700,00", "650,00"]) {
        assert!(row.iter().any(|t| t.starts_with(balance)), "row {row:?} shows balance {balance}");
    }
}
