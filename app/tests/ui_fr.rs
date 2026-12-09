//! The interface in French (its own process: the language is process-wide).

use std::path::{Path, PathBuf};

use eframe::egui::accesskit::Role;
use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use mny_model::{AccountInput, AccountKind, Amount, Book};
use moneyrebuilt::app::MoneyApp;
use moneyrebuilt::i18n::Lang;

fn shot(h: &mut Harness<'_, MoneyApp>, name: &str) {
    let Ok(dir) = std::env::var("MR_TEST_SHOTS") else { return };
    if let Ok(img) = h.render() {
        img.save(Path::new(&dir).join(format!("{name}.png"))).unwrap();
    }
}

fn click(h: &mut Harness<'_, MoneyApp>, label: &str) {
    let node = h
        .get_all_by_label(label)
        .find(|n| !matches!(n.accesskit_node().role(), Role::Label | Role::TextRun))
        .unwrap_or_else(|| panic!("no clickable {label:?}"));
    node.click();
    h.run();
}

fn fill(h: &mut Harness<'_, MoneyApp>, label: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, label).focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_role_and_label(Role::TextInput, label).type_text(text);
    h.run();
}

#[test]
fn french_interface() {
    unsafe { std::env::set_var("MR_LANG", "fr") };
    let dir: PathBuf = std::env::temp_dir().join(format!("mr-ui-fr-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("test.mrb");
    let mut b = Book::new_empty(0x040C);
    let mut chk = AccountInput::new("Compte courant", AccountKind::Bank);
    chk.opening_balance = Amount::from_units(1000);
    b.add_account(&chk).unwrap();
    mny_model::store::save(&b, &path, None).unwrap();

    let p = path.clone();
    let mut h = Harness::builder().with_size(egui::vec2(1360.0, 860.0)).allow_missing_glyphs().build_eframe(move |cc| {
        let mut app = MoneyApp::new(cc, Some(p));
        app.set_language(Lang::Fr);
        app
    });
    h.run();
    // Navigation in French.
    for label in ["Accueil", "Comptes", "Échéancier", "Budget", "Rapports", "Catégories", "Bénéficiaires", "Titres"] {
        assert!(h.query_all_by_label(label).next().is_some(), "{label}");
    }
    shot(&mut h, "fr_home");
    click(&mut h, "Compte courant");
    assert!(h.query_all_by_label("+ Nouvelle opération").next().is_some());
    fill(&mut h, "Bénéficiaire", "Boulangerie");
    fill(&mut h, "Montant", "12,50");
    click(&mut h, "Valider");
    shot(&mut h, "fr_register");
    let book = &h.state().doc().unwrap().book;
    assert_eq!(book.transactions().len(), 1);
    assert_eq!(book.transactions()[0].amount, Amount(-125_000));
    // Back to English with the toggle.
    click(&mut h, "EN");
    assert!(h.query_all_by_label("+ New transaction").next().is_some());
}
