//! A new, empty book with starter categories and currencies.

use crate::*;

type Tree = &'static [(&'static str, &'static [&'static str])];

const INCOME_FR: Tree = &[
    ("Salaires", &["Salaire net", "Primes", "Heures supplémentaires"]),
    ("Placements", &["Intérêts", "Dividendes", "Plus-values"]),
    ("Autres revenus", &["Allocations", "Cadeaux reçus", "Remboursements"]),
];
const EXPENSE_FR: Tree = &[
    ("Alimentation", &["Courses", "Restaurants", "Cafés"]),
    ("Logement", &["Loyer", "Crédit immobilier", "Charges", "Entretien"]),
    ("Factures", &["Électricité", "Gaz", "Eau", "Internet", "Téléphone mobile", "Assurance habitation"]),
    ("Transports", &["Carburant", "Entretien véhicule", "Assurance auto", "Parking et péage", "Transports en commun"]),
    ("Santé", &["Médecin", "Pharmacie", "Mutuelle"]),
    ("Loisirs", &["Sorties", "Sport", "Voyages", "Livres et musique"]),
    ("Habillement", &[]),
    ("Enfants", &["Garde", "Scolarité", "Activités"]),
    ("Impôts", &["Impôt sur le revenu", "Taxe foncière"]),
    ("Frais bancaires", &["Frais", "Intérêts payés"]),
    ("Dons et cadeaux", &[]),
    ("Épargne", &[]),
    ("Divers", &[]),
];
const INCOME_EN: Tree = &[
    ("Wages", &["Net pay", "Bonus", "Overtime"]),
    ("Investments", &["Interest", "Dividends", "Capital gains"]),
    ("Other income", &["Benefits", "Gifts received", "Refunds"]),
];
const EXPENSE_EN: Tree = &[
    ("Food", &["Groceries", "Restaurants", "Coffee"]),
    ("Housing", &["Rent", "Mortgage", "Service charges", "Repairs"]),
    ("Bills", &["Electricity", "Gas", "Water", "Internet", "Mobile phone", "Home insurance"]),
    ("Transport", &["Fuel", "Car maintenance", "Car insurance", "Parking and tolls", "Public transport"]),
    ("Health", &["Doctor", "Pharmacy", "Health insurance"]),
    ("Leisure", &["Going out", "Sport", "Travel", "Books and music"]),
    ("Clothing", &[]),
    ("Children", &["Childcare", "School", "Activities"]),
    ("Taxes", &["Income tax", "Property tax"]),
    ("Bank charges", &["Fees", "Interest paid"]),
    ("Gifts and donations", &[]),
    ("Savings", &[]),
    ("Miscellaneous", &[]),
];

impl Book {
    /// An empty book. `lcid` selects the language of the starter
    /// categories and the default currency (French → EUR, else USD).
    pub fn new_empty(lcid: i32) -> Book {
        let french = lcid & 0x3FF == 0x0C;
        let mut book = Book::default();
        let currencies = [
            ("Euro", "EUR", "€"),
            ("US dollar", "USD", "$"),
            ("Pound sterling", "GBP", "£"),
            ("Swiss franc", "CHF", "CHF"),
            ("Canadian dollar", "CAD", "$CA"),
            ("Japanese yen", "JPY", "¥"),
        ];
        for (i, (name, iso, sym)) in currencies.iter().enumerate() {
            book.currencies.push(Currency {
                id: i as i32 + 1,
                name: name.to_string(),
                iso: iso.to_string(),
                hidden: false,
                stored_symbol: sym.to_string(),
            });
        }
        let europe = french || matches!(lcid & 0x3FF, 0x07 | 0x10 | 0x0A | 0x13 | 0x16);
        book.info = FileInfo { default_currency: Some(if europe { 1 } else { 2 }), lcid: Some(lcid), active_budget: None, money_file: None };

        let (roots, income, expense) =
            if french { (["REVENUS", "DÉPENSES"], INCOME_FR, EXPENSE_FR) } else { (["INCOME", "EXPENSES"], INCOME_EN, EXPENSE_EN) };
        let mut next = 1;
        for (root_name, kind, tree) in [(roots[0], CategoryKind::Income, income), (roots[1], CategoryKind::Expense, expense)] {
            let root = next;
            next += 1;
            book.categories.push(Category { id: root, name: root_name.to_string(), parent: None, level: 0, kind, hidden: false, tax_related: false });
            for (name, children) in tree.iter() {
                let id = next;
                next += 1;
                book.categories.push(Category { id, name: name.to_string(), parent: Some(root), level: 1, kind, hidden: false, tax_related: false });
                for child in children.iter() {
                    book.categories.push(Category {
                        id: next,
                        name: child.to_string(),
                        parent: Some(id),
                        level: 2,
                        kind,
                        hidden: false,
                        tax_related: false,
                    });
                    next += 1;
                }
            }
        }
        book.next_txn_id = 1;
        book.reindex();
        book
    }

    /// Suffix Money gives an investment account's cash account.
    pub(crate) fn cash_suffix(&self) -> &'static str {
        if self.info.lcid.is_some_and(|l| l & 0x3FF == 0x0C) { " (Liquidités)" } else { " (cash)" }
    }

    /// Finds a category by its "Parent : Child" path (case-insensitive).
    pub fn category_by_path(&self, path: &str) -> Option<CategoryId> {
        let want = path.trim().to_lowercase();
        self.categories.iter().find(|c| self.category_path(c.id).to_lowercase() == want).map(|c| c.id)
    }
}

impl Frequency {
    pub const ONCE: Frequency = Frequency { code: 0, count: 1.0 };
    pub const DAILY: Frequency = Frequency { code: 1, count: 1.0 };
    pub const WEEKLY: Frequency = Frequency { code: 2, count: 1.0 };
    pub const MONTHLY: Frequency = Frequency { code: 3, count: 1.0 };
    pub const QUARTERLY: Frequency = Frequency { code: 4, count: 1.0 };
    pub const YEARLY: Frequency = Frequency { code: 5, count: 1.0 };
}
