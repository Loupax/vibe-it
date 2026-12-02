//! Amazon.de order confirmations (bestellbestaetigung@amazon.de), read from
//! the text `aide unpack` made of them. Everything that knows their layout is
//! in this file, and each place that does is marked `LAYOUT:`.
//!
//! Two layouts are known:
//!
//! - The older one (to 2025; subjects "Your Amazon.de order of ...", "Deine
//!   Amazon.de Bestellung von ..."): the order numbers are listed at the top,
//!   one "Order #..." line each. Then comes one section per order, each ending
//!   in a line of "=". A section does not repeat its number: the sections are
//!   in the order of the list. Its items follow "Ordered item(s):", each a name
//!   and a price, and it ends with "Order Total Including VAT:". Some mails
//!   instead have an "Order summary" section with the number, the date, the
//!   figures and the payment method.
//! - The newer one (from 2025; subjects "Ordered: ..."): each order has
//!   "Order #" and its number, its items as "* name", "Quantity: n" and the
//!   price, and then "Total" and the amount.

use std::sync::LazyLock;

use regex::Regex;

use super::{Gap, Parsed};

/// Compile a pattern the first time it is used, then keep it.
macro_rules! regex {
    ($pattern:expr) => {{
        static REGEX: LazyLock<Regex> =
            LazyLock::new(|| Regex::new($pattern).expect("the pattern is valid"));
        &*REGEX
    }};
}

const VENDOR: &str = "Amazon.de";

/// An amount in cents.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Money {
    cents: i64,
    currency: &'static str,
}

impl Money {
    fn show(self) -> String {
        let sign = if self.cents < 0 { "-" } else { "" };
        let cents = self.cents.abs();
        format!("{sign}{}.{:02} {}", cents / 100, cents % 100, self.currency)
    }

    /// With a sign either way: "+3.99 EUR", "-0.99 EUR".
    fn show_signed(self) -> String {
        if self.cents < 0 {
            self.show()
        } else {
            format!("+{}", self.show())
        }
    }
}

/// An amount found in a line, and where.
struct Found {
    money: Money,
    start: usize,
    end: usize,
}

/// LAYOUT: the currencies.
fn currency(symbol: &str) -> Option<&'static str> {
    match symbol {
        "EUR" | "€" => Some("EUR"),
        _ => None,
    }
}

/// A number as Amazon.de writes it, in cents: "9,99", "30.99", "49.9", "168",
/// "1.234,56", "1,234.56". A separator followed by one or two digits at the
/// end is the decimal one; others must be followed by three digits.
fn cents(number: &str) -> Option<i64> {
    let number = number.trim_end_matches(['.', ',']);
    let (whole, fraction) = match number.rfind(['.', ',']) {
        Some(at) if (2..=3).contains(&(number.len() - at)) => (&number[..at], &number[at + 1..]),
        _ => (number, ""),
    };
    let mut digits = String::new();
    for (index, group) in whole.split(['.', ',']).enumerate() {
        if group.is_empty() || (index > 0 && group.len() != 3) {
            return None;
        }
        digits.push_str(group);
    }
    let whole: i64 = digits.parse().ok()?;
    let fraction: i64 = match fraction.len() {
        0 => 0,
        1 => fraction.parse::<i64>().ok()? * 10,
        _ => fraction.parse().ok()?,
    };
    whole.checked_mul(100)?.checked_add(fraction)
}

/// How a layout writes its amounts.
#[derive(Clone, Copy)]
enum Form {
    /// LAYOUT, older: "EUR 9,99", "-EUR 3,99".
    CurrencyFirst,
    /// LAYOUT, newer: "30.99 EUR", "49.9 EUR", "168 EUR".
    CurrencyLast,
}

/// The amounts in a line, written the layout's way. Others, such as "€250"
/// in a product's name, are part of the text. A number next to the currency
/// that is not one, such as "EUR 1.23.4", is a failure.
fn amounts(line: &str, form: Form) -> Result<Vec<Found>, String> {
    let (pattern, sign, symbol, number) = match form {
        Form::CurrencyFirst => (regex!(r"(-)?(EUR)\s?(\d[\d.,]*)"), 1, 2, 3),
        Form::CurrencyLast => (regex!(r"(-)?\b(\d[\d.,]*)\s?(EUR)\b"), 1, 3, 2),
    };
    pattern
        .captures_iter(line)
        .map(|caps| {
            let whole = caps.get(0).expect("always there");
            let currency = currency(&caps[symbol]).ok_or("an amount that cannot be read")?;
            let cents = cents(&caps[number]).ok_or("an amount that cannot be read")?;
            let negative = caps.get(sign).is_some();
            Ok(Found {
                money: Money {
                    cents: if negative { -cents } else { cents },
                    currency,
                },
                start: whole.start(),
                end: whole.end(),
            })
        })
        .collect()
}

/// LAYOUT: an Amazon order number.
fn order_number(line: &str) -> Option<&str> {
    regex!(r"\b\d{3}-\d{7}-\d{7}\b")
        .find(line)
        .map(|found| found.as_str())
}

/// The figures of an order besides its items.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Figure {
    /// The items together.
    Subtotal,
    Shipping,
    /// Taken off the items' prices.
    Discount,
    /// Everything before VAT.
    Net,
    Vat,
    Total,
}

/// LAYOUT: the labels of the figures, in lower case, as the line starts.
/// The first that fits wins, so longer labels come first.
const FIGURES: &[(&str, Figure)] = &[
    ("order total including vat", Figure::Total),
    ("order grand total", Figure::Total),
    ("order total", Figure::Total),
    ("endbetrag inkl. ust.", Figure::Total),
    ("endbetrag", Figure::Total),
    ("gesamtbetrag", Figure::Total),
    ("gesamtsumme", Figure::Total),
    ("total before vat", Figure::Net),
    ("subtotal before vat", Figure::Net),
    ("summe ohne ust", Figure::Net),
    ("item subtotal", Figure::Subtotal),
    ("zwischensumme", Figure::Subtotal),
    ("subtotal", Figure::Subtotal),
    ("delivery and handling", Figure::Shipping),
    ("delivery & handling", Figure::Shipping),
    ("verpackung und versand", Figure::Shipping),
    ("verpackung & versand", Figure::Shipping),
    ("promotion applied", Figure::Discount),
    ("gutschein eingelöst", Figure::Discount),
    ("rabatt", Figure::Discount),
    ("vat", Figure::Vat),
    ("ust.", Figure::Vat),
    ("mwst", Figure::Vat),
    ("total", Figure::Total),
    ("summe", Figure::Total),
];

/// Whether a line starts with a label: the label, then no further letter.
fn starts_with_label(line: &str, label: &str) -> bool {
    let lower = line.to_lowercase();
    lower.starts_with(label)
        && !lower[label.len()..]
            .chars()
            .next()
            .is_some_and(char::is_alphabetic)
}

fn figure(line: &str) -> Option<Figure> {
    FIGURES
        .iter()
        .find(|(label, _)| starts_with_label(line, label))
        .map(|(_, figure)| *figure)
}

/// LAYOUT: "Quantity: 2", "Qty: 2", "Menge: 2".
fn quantity(line: &str) -> Option<u32> {
    let caps = regex!(r"(?i)^(?:quantity|qty|menge|anzahl)\s*:?\s*(\d+)$").captures(line)?;
    caps[1].parse().ok()
}

/// LAYOUT: the month names, English and German, and their short forms.
fn month(name: &str) -> Option<u32> {
    let name = name.to_lowercase();
    let months = [
        ["jan", "january", "januar"],
        ["feb", "february", "februar"],
        ["mar", "march", "märz"],
        ["apr", "april", "april"],
        ["may", "may", "mai"],
        ["jun", "june", "juni"],
        ["jul", "july", "juli"],
        ["aug", "august", "august"],
        ["sep", "september", "september"],
        ["oct", "october", "oktober"],
        ["nov", "november", "november"],
        ["dec", "december", "dezember"],
    ];
    let extra = [("mär", 3), ("okt", 10), ("dez", 12), ("sept", 9)];
    months
        .iter()
        .position(|names| names.contains(&name.as_str()))
        .map(|index| index as u32 + 1)
        .or_else(|| {
            extra
                .iter()
                .find(|(short, _)| *short == name)
                .map(|(_, number)| *number)
        })
}

/// A date in a line, as YYYY-MM-DD. LAYOUT: "9. February 2021",
/// "9 February 2021", "February 9, 2021", "09.02.2021".
fn date(text: &str) -> Option<String> {
    let valid = |year: &str, month: u32, day: &str| {
        let day: u32 = day.parse().ok()?;
        ((1..=12).contains(&month) && (1..=31).contains(&day))
            .then(|| format!("{year}-{month:02}-{day:02}"))
    };
    if let Some(caps) = regex!(r"\b(\d{1,2})\.(\d{1,2})\.(\d{4})\b").captures(text) {
        return valid(&caps[3], caps[2].parse().ok()?, &caps[1]);
    }
    if let Some(caps) = regex!(r"\b(\d{1,2})\.?\s+(\p{L}+)\.?\s+(\d{4})\b").captures(text) {
        return valid(&caps[3], month(&caps[2])?, &caps[1]);
    }
    if let Some(caps) = regex!(r"\b(\p{L}+)\.?\s+(\d{1,2}),?\s+(\d{4})\b").captures(text) {
        return valid(&caps[3], month(&caps[1])?, &caps[2]);
    }
    None
}

/// LAYOUT: what comes before the order date: "Placed on 9. February 2021".
const PLACED: &[&str] = &["placed on ", "bestellt am ", "aufgegeben am "];

/// LAYOUT: what comes before the payment method.
const PAYMENT: &[&str] = &[
    "selected payment method:",
    "payment method:",
    "gewählte zahlungsart:",
    "zahlungsart:",
];

/// LAYOUT: the line before an older section's items, which may go on with
/// the first item.
const ITEMS: &[&str] = &[
    "ordered item(s):",
    "orderd item(s):",
    "bestellte(r) artikel:",
];

/// LAYOUT: lines about an item in the older layout that are not its name:
/// "Condition: New", "Sold by: ...", "Fulfilled by Amazon".
const DETAILS: &[&str] = &[
    "condition:",
    "sold by:",
    "fulfilled by",
    "zustand:",
    "verkauft von:",
    "versand durch",
    "gift wrap:",
    "gift message:",
    "geschenkverpackung:",
    "geschenknachricht:",
];

/// LAYOUT: in the older layout's text the lines about an item sometimes run
/// on into the next item's name and price, as "...Fulfilled by AmazonName
/// EUR 9,99". These end the lines about an item, so the name starts after
/// the last of them. Without one, where the name starts is not known.
const GLUE: &[&str] = &[
    "Fulfilled by Amazon",
    "Versand durch Amazon",
    "Amazon EU S.a.r.L.",
    "Amazon EU S.à r.l.",
];

/// The text after the last of the markers, if it has any.
fn after_last<'a>(text: &'a str, markers: &[&str]) -> Option<&'a str> {
    let end = markers
        .iter()
        .filter_map(|marker| text.rfind(marker).map(|at| at + marker.len()))
        .max()?;
    let rest = text[end..].trim();
    (!rest.is_empty()).then_some(rest)
}

#[derive(Debug)]
struct Item {
    name: String,
    quantity: Option<u32>,
    /// What the line costs: the price of one, times the quantity.
    price: Money,
    /// The price of one, when the quantity is more than one.
    each: Option<Money>,
}

#[derive(Debug, Default)]
struct Order {
    number: Option<String>,
    date: Option<String>,
    /// Empty in an order summary that lists none.
    items: Vec<Item>,
    figures: Vec<(Figure, Money)>,
    /// What the items, shipping and discounts shown add up to, when that is
    /// not the total and the mail does not say why.
    differs: Option<Money>,
}

impl Order {
    fn is_empty(&self) -> bool {
        self.items.is_empty() && self.figures.is_empty()
    }

    /// The one amount of a figure; the same amount twice is fine.
    fn one(&self, wanted: Figure, n: usize) -> Result<Option<Money>, String> {
        let mut found = None;
        for (figure, money) in &self.figures {
            if *figure != wanted {
                continue;
            }
            match found {
                Some(other) if other != *money => {
                    return Err(format!("order {n}: a figure is given twice, differently"));
                }
                _ => found = Some(*money),
            }
        }
        Ok(found)
    }

    /// The amount before VAT and the VAT, if the order shows both.
    fn before_vat(&self, n: usize) -> Result<Option<(Money, Money)>, String> {
        Ok(
            match (self.one(Figure::Net, n)?, self.one(Figure::Vat, n)?) {
                (Some(net), Some(vat)) => Some((net, vat)),
                (None, None) => None,
                _ => return Err(format!("order {n}: VAT without the amount before it")),
            },
        )
    }
}

/// A whole mail.
#[derive(Debug, Default)]
struct Receipt {
    orders: Vec<Order>,
    payment: Option<String>,
}

/// LAYOUT: a line of "=" ends a section of the older layout.
fn is_rule(line: &str) -> bool {
    line.len() >= 20 && line.chars().all(|c| c == '=')
}

fn after_prefix<'a>(line: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    let lower = line.to_lowercase();
    prefixes.iter().find_map(|prefix| {
        // Lower case can change a line's length; then the line is not one.
        (lower.starts_with(prefix) && lower.len() == line.len())
            .then(|| line[prefix.len()..].trim())
    })
}

/// The payment method without card digits. LAYOUT: "Visa ending in 1234".
fn payment(value: &str) -> Option<String> {
    let value = regex!(r"(?i)\s*(ending in|endet auf|mit endziffern).*$").replace(value, "");
    let value = value.trim_matches(|c: char| c.is_whitespace() || c == '*' || c == ':');
    (!value.is_empty()).then(|| value.to_string())
}

/// What the older layout's sections hold, before they are paired with the
/// order numbers.
fn read_older(lines: &[&str]) -> Result<Receipt, String> {
    let mut receipt = Receipt::default();
    let mut listed: Vec<String> = Vec::new();
    let chunks: Vec<&[&str]> = lines.split(|line| is_rule(line)).collect();
    // After the last rule comes the footer.
    let sections = &chunks[..chunks.len() - 1];
    for (index, chunk) in sections.iter().enumerate() {
        let mut order = Order::default();
        let mut in_items = false;
        // LAYOUT: an item's name is the one line before its price.
        let mut name: Option<&str> = None;
        let mut label: Option<Figure> = None;
        let mut waiting_for_payment = false;
        for &line in chunk.iter() {
            let mut line = line;
            if line.starts_with("http") {
                continue;
            }
            if let Some(rest) = after_prefix(line, ITEMS) {
                in_items = true;
                name = None;
                if rest.is_empty() {
                    continue;
                }
                line = rest;
            }
            if waiting_for_payment {
                waiting_for_payment = false;
                receipt.payment = receipt.payment.or_else(|| payment(line));
                continue;
            }
            if let Some(rest) = after_prefix(line, PAYMENT) {
                match payment(rest) {
                    Some(method) => receipt.payment = receipt.payment.or(Some(method)),
                    None => waiting_for_payment = true,
                }
                continue;
            }
            if let Some(number) = order_number(line) {
                // At the top: the list. In a section: its own number.
                if index == 0 && !in_items {
                    if !listed.iter().any(|n| n == number) {
                        listed.push(number.to_string());
                    }
                } else {
                    order.number = Some(number.to_string());
                }
                continue;
            }
            let lower = line.to_lowercase();
            if let Some(at) = PLACED.iter().find_map(|placed| lower.find(placed)) {
                order.date = Some(date(&line[at..]).ok_or("cannot read the order date")?);
                continue;
            }
            // LAYOUT: the older layout writes "3 x Name", never such a line.
            if quantity(line).is_some() {
                return Err("a quantity line in the older layout".into());
            }
            let found = amounts(line, Form::CurrencyFirst)?;
            if found.len() > 1 {
                return Err("a line with several amounts".into());
            }
            let kind = figure(line);
            match (found.first(), kind) {
                (Some(found), Some(kind)) => {
                    order.figures.push((kind, found.money));
                    in_items = false;
                }
                (None, Some(kind)) if line.trim_end_matches(':').len() < 40 => label = Some(kind),
                (Some(found), None) => {
                    if let Some(kind) = label.take() {
                        order.figures.push((kind, found.money));
                        in_items = false;
                        continue;
                    }
                    if !in_items {
                        return Err("an amount outside the items".into());
                    }
                    let mut glued = line[..found.start].trim();
                    if DETAILS.iter().any(|d| starts_with_label(line, d)) {
                        // The next item glued to the line about the one before.
                        glued = after_last(glued, GLUE)
                            .ok_or("an item glued to the line about the one before")?;
                    }
                    let name = match (glued, name.take()) {
                        ("", None) => return Err("a price without an item".into()),
                        ("", Some(name)) => name,
                        (glued, _) => glued,
                    };
                    order.items.push(older_item(name, found.money));
                }
                (None, _) => {
                    if in_items {
                        let detail = DETAILS.iter().any(|d| starts_with_label(line, d));
                        name = (!detail).then_some(line);
                    }
                }
            }
        }
        if !order.is_empty() {
            receipt.orders.push(order);
        }
    }
    pair(&mut receipt.orders, listed)?;
    Ok(receipt)
}

/// An item of the older layout. LAYOUT: a quantity is written before the
/// name, "3 x Name", and the price shown is for one. Of the five mails with
/// one, a single item's price times its quantity is the only reading under
/// which one mail adds up exactly, and it brings the four others closer to
/// their totals than the price taken for the line (DECISIONS.md).
fn older_item(name: &str, price: Money) -> Item {
    if let Some(caps) = regex!(r"^(\d+) x (.+)$").captures(name)
        && let Ok(quantity) = caps[1].parse::<u32>()
        && quantity > 0
    {
        return Item {
            name: caps[2].trim().to_string(),
            quantity: Some(quantity),
            price: Money {
                cents: price.cents * i64::from(quantity),
                ..price
            },
            each: (quantity > 1).then_some(price),
        };
    }
    Item {
        name: name.to_string(),
        quantity: None,
        price,
        each: None,
    }
}

/// Give the older layout's sections their order numbers. A section without
/// its own takes the next listed number not taken by another.
fn pair(orders: &mut [Order], listed: Vec<String>) -> Result<(), String> {
    for order in orders.iter() {
        if let Some(number) = &order.number
            && !listed.is_empty()
            && !listed.contains(number)
        {
            return Err("a section's order number is not in the list at the top".into());
        }
    }
    let taken: Vec<String> = orders.iter().filter_map(|o| o.number.clone()).collect();
    let mut free = listed.into_iter().filter(|number| !taken.contains(number));
    for order in orders.iter_mut() {
        if order.number.is_none() {
            order.number = Some(free.next().ok_or("more sections than order numbers")?);
        }
    }
    if free.next().is_some() {
        return Err("more order numbers than sections".into());
    }
    Ok(())
}

/// The newer layout.
fn read_newer(lines: &[&str]) -> Result<Receipt, String> {
    let mut receipt = Receipt::default();
    let mut order: Option<Order> = None;
    let mut name: Option<String> = None;
    let mut count = None;
    let mut label: Option<Figure> = None;
    let mut wants_number = false;
    for &line in lines {
        if line.starts_with("http") {
            continue;
        }
        // LAYOUT: "Order #" and the number on the next line, or both on one.
        let lower = line.to_lowercase();
        let heading = lower.starts_with("order #") || lower.starts_with("bestellung #");
        if let Some(number) = order_number(line)
            && (wants_number || heading || line == number)
        {
            wants_number = false;
            if name.is_some() {
                return Err("an item without a price".into());
            }
            receipt.orders.extend(order.take());
            // LAYOUT: an order sent in several deliveries has its number
            // again over each, and its total once, at the end.
            let earlier = receipt
                .orders
                .iter()
                .position(|o| o.number.as_deref() == Some(number));
            order = Some(match earlier {
                Some(index) => receipt.orders.remove(index),
                None => Order {
                    number: Some(number.to_string()),
                    ..Order::default()
                },
            });
            continue;
        }
        if heading {
            wants_number = true;
            continue;
        }
        wants_number = false;
        // LAYOUT: an item starts with "* ".
        if let Some(rest) = line.strip_prefix("* ") {
            if order.is_none() {
                return Err("an item before any order number".into());
            }
            if name.is_some() {
                return Err("an item without a price".into());
            }
            name = Some(rest.trim().to_string());
            continue;
        }
        if let Some(n) = quantity(line) {
            count = Some(n);
            continue;
        }
        if let Some(rest) = after_prefix(line, PAYMENT) {
            receipt.payment = receipt.payment.or_else(|| payment(rest));
            continue;
        }
        let found = amounts(line, Form::CurrencyLast)?;
        if found.len() > 1 {
            return Err("a line with several amounts".into());
        }
        let kind = figure(line);
        let Some(current) = order.as_mut() else {
            if !found.is_empty() {
                return Err("an amount before any order number".into());
            }
            continue;
        };
        match (found.first(), kind) {
            (Some(found), Some(kind)) => current.figures.push((kind, found.money)),
            (None, Some(kind)) if line.trim_end_matches(':').len() < 40 => {
                if name.is_some() {
                    return Err("an item without a price".into());
                }
                label = Some(kind);
            }
            (Some(found), None) => {
                if !line[..found.start].trim().is_empty() || !line[found.end..].trim().is_empty() {
                    return Err("an amount with text the parser does not know".into());
                }
                if let Some(kind) = label.take() {
                    current.figures.push((kind, found.money));
                } else if let Some(name) = name.take() {
                    // LAYOUT: the newer layout gives the price of one.
                    let quantity = count.take();
                    let each = found.money;
                    let times = i64::from(quantity.unwrap_or(1));
                    current.items.push(Item {
                        name,
                        quantity,
                        price: Money {
                            cents: each.cents * times,
                            ..each
                        },
                        each: (times > 1).then_some(each),
                    });
                } else {
                    return Err("an amount the parser does not know".into());
                }
            }
            (None, _) => {
                // A name that goes on over another line.
                if let (Some(name), None) = (name.as_mut(), count) {
                    name.push(' ');
                    name.push_str(line);
                }
            }
        }
    }
    if name.is_some() {
        return Err("an item without a price".into());
    }
    receipt.orders.extend(order);
    Ok(receipt)
}

/// Every order has a total, and the figures the mail shows agree with each
/// other. Two gaps in a mail are read and said, not failed: a total that the
/// items, shipping and discounts shown do not add up to (`Order::differs`),
/// and an order summary that lists no items.
fn check(receipt: &mut Receipt) -> Result<(), String> {
    if receipt.orders.is_empty() {
        return Err("no order".into());
    }
    let currencies: Vec<&str> = receipt
        .orders
        .iter()
        .flat_map(|order| {
            let items = order.items.iter().map(|item| item.price.currency);
            items.chain(order.figures.iter().map(|(_, money)| money.currency))
        })
        .collect();
    if currencies.windows(2).any(|pair| pair[0] != pair[1]) {
        return Err("mixed currencies".into());
    }
    for (index, order) in receipt.orders.iter_mut().enumerate() {
        let n = index + 1;
        if order.number.is_none() {
            return Err(format!("order {n}: no order number"));
        }
        if order.items.iter().any(|item| item.price.cents < 0) {
            return Err(format!("order {n}: a negative price"));
        }
        let total = order
            .one(Figure::Total, n)?
            .ok_or(format!("order {n}: no total"))?;
        let items: i64 = order.items.iter().map(|item| item.price.cents).sum();
        let shipping = order.one(Figure::Shipping, n)?.map_or(0, |m| m.cents);
        let discounts: i64 = order
            .figures
            .iter()
            .filter(|(figure, _)| *figure == Figure::Discount)
            .map(|(_, money)| money.cents.abs())
            .sum();
        if let Some((net, vat)) = order.before_vat(n)? {
            // LAYOUT: with VAT shown, the subtotal and the shipping are
            // before VAT, and the items' prices include it.
            if net.cents + vat.cents != total.cents {
                return Err(format!("order {n}: the figures do not add up to the total"));
            }
            let subtotal = order.one(Figure::Subtotal, n)?.map_or(0, |m| m.cents);
            if !order.items.is_empty() && (items < subtotal || items > total.cents + discounts) {
                return Err(format!("order {n}: the items do not fit the subtotal"));
            }
            continue;
        }
        if order.items.is_empty() {
            continue;
        }
        if let Some(subtotal) = order.one(Figure::Subtotal, n)?
            && subtotal.cents != items
        {
            return Err(format!(
                "order {n}: the items do not add up to the subtotal"
            ));
        }
        // Amazon leaves out a coupon or the shipping at times: then the mail
        // has a gap, which the text says, rather than a layout to fix.
        let expected = items + shipping - discounts;
        if expected != total.cents {
            order.differs = Some(Money {
                cents: expected,
                ..total
            });
        }
    }
    Ok(())
}

/// What the subject says of the items: the name of one, as written, and how
/// many more; or only how many. LAYOUT: `Your Amazon.de order of "Name" and
/// 2 more item(s)`, `Deine Amazon.de Bestellung von "Name" und 1 andere(r)
/// Artikel.`, `Ordered: ‘Name’ and 1 more item` (the 1 between invisible marks), `Your Amazon.de order
/// #... of 4 items`.
#[derive(Debug, PartialEq)]
enum Named {
    One { name: String, more: u32 },
    Count(u32),
    Nothing,
}

fn named(subject: &str) -> Named {
    // Amazon puts numbers between invisible direction marks at times.
    let subject: String = subject
        .chars()
        .filter(|c| !matches!(c, '\u{2066}'..='\u{2069}'))
        .collect();
    let quoted = regex!(r#"["‘“](.+)["’”](?:\s+(?:and|und)\s+(\d+)\s+(?:more|andere))?"#);
    if let Some(caps) = quoted.captures(&subject) {
        let more = caps
            .get(2)
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(0);
        return Named::One {
            name: caps[1].to_string(),
            more,
        };
    }
    match regex!(r"\bof (\d+) items?\b").captures(&subject) {
        Some(caps) => caps[1].parse().map_or(Named::Nothing, Named::Count),
        None => Named::Nothing,
    }
}

/// The line for an order whose items the mail does not list.
fn not_listed(subject: Option<&str>) -> String {
    match subject.map_or(Named::Nothing, named) {
        Named::One { name, more: 0 } => {
            format!("Items not listed in the mail; the subject names \"{name}\"")
        }
        Named::One { name, more } => {
            format!("Items not listed in the mail; the subject names \"{name}\" and {more} more")
        }
        Named::Count(count) => {
            let items = if count == 1 { "item" } else { "items" };
            format!("Items not listed in the mail; the subject says {count} {items}")
        }
        Named::Nothing => "Items not listed in the mail.".to_string(),
    }
}

/// The record's text, in the shape the instructions give for receipts.
fn text(receipt: &Receipt, date: Option<&str>, subject: Option<&str>) -> String {
    let mut out = vec![VENDOR.to_string()];
    if let Some(date) = date {
        out.push(format!("Order date: {date}"));
    }
    for order in &receipt.orders {
        if receipt.orders.len() > 1 {
            out.push(String::new());
        }
        out.push(format!(
            "Order {}",
            order.number.as_deref().unwrap_or("(no number)")
        ));
        if date.is_none()
            && let Some(own) = &order.date
        {
            out.push(format!("Order date: {own}"));
        }
        for item in &order.items {
            let quantity = match (item.quantity, item.each) {
                (Some(n), Some(each)) => format!(", {n} at {} each", each.show()),
                (Some(n), None) if n != 1 => format!(", quantity {n}"),
                _ => String::new(),
            };
            out.push(format!("{}{quantity}: {}", item.name, item.price.show()));
        }
        if order.items.is_empty() {
            out.push(not_listed(subject));
        }
        // Every figure the mail shows, once, in its order; the total last.
        let net = order.figures.iter().any(|(f, _)| *f == Figure::Net);
        let mut shown: Vec<(Figure, Money)> = Vec::new();
        for &(figure, money) in &order.figures {
            if figure == Figure::Total || shown.contains(&(figure, money)) {
                continue;
            }
            shown.push((figure, money));
            let label = match figure {
                Figure::Subtotal if net => "Item subtotal (before VAT)",
                Figure::Subtotal => "Item subtotal",
                Figure::Shipping if net => "Shipping (before VAT)",
                Figure::Shipping => "Shipping",
                Figure::Discount => "Discount",
                Figure::Net => "Subtotal before VAT",
                Figure::Vat => "VAT (included)",
                Figure::Total => unreachable!("skipped above"),
            };
            out.push(format!("{label}: {}", money.show()));
        }
        if let Some((_, total)) = order.figures.iter().find(|(f, _)| *f == Figure::Total) {
            match order.differs {
                Some(sum) => out.push(format!(
                    "Total {} differs from the items ({}) by {}; the mail does not say why",
                    total.show(),
                    sum.show(),
                    Money {
                        cents: total.cents - sum.cents,
                        ..*total
                    }
                    .show_signed()
                )),
                None => out.push(format!("Total: {}", total.show())),
            }
        }
    }
    if receipt.orders.len() > 1 {
        out.push(String::new());
    }
    if let Some(payment) = &receipt.payment {
        out.push(format!("Payment: {payment}"));
    }
    out.join("\n") + "\n"
}

/// Read an Amazon.de order confirmation, all or nothing. The subject names
/// the items an order summary leaves out.
pub fn read(message: &str, subject: Option<&str>) -> Result<Parsed, String> {
    let lines: Vec<&str> = message
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let mut receipt = if lines.iter().any(|line| is_rule(line)) {
        read_older(&lines)?
    } else {
        read_newer(&lines)?
    };
    check(&mut receipt)?;
    // One date for the mail if the orders state the same one.
    let mut dates = receipt.orders.iter().map(|order| order.date.as_deref());
    let first = dates.next().flatten();
    let event_date = dates.all(|other| other == first).then_some(first).flatten();
    let mut gaps = Vec::new();
    if receipt.orders.iter().any(|order| order.differs.is_some()) {
        gaps.push(Gap::TotalDiffers);
    }
    if receipt.orders.iter().any(|order| order.items.is_empty()) {
        gaps.push(Gap::ItemsNotListed);
    }
    Ok(Parsed {
        event_date: event_date.map(str::to_string),
        text: text(&receipt, event_date, subject),
        gaps,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Made-up mails in the structure of the real ones (`aide unpack`'s text
    // of them). Names, numbers and prices are invented.

    const RULE: &str = "=======================================================";

    /// The older layout, in English: two orders listed at the top, a section
    /// each, in the same order.
    fn older_two_orders() -> String {
        format!(
            "Amazon.de Order Confirmation\n\
             Order #301-1111111-1111111\n\
             Order #301-2222222-2222222\n\
             https://www.amazon.de/ref=x\n\
             ______________________________\n\n\
             Hello,\n\n\
             Thanks for your order. We'll let you know once your item(s) have dispatched.\n\
             Your purchase has been divided into 2 orders.\n\n\
             \x20    Arriving:\n          Monday, 1 June\n\
             \x20    Your order will be sent to:\n          Alex\n          Springfield\n\n\
             Ordered item(s):\n\
             \x20    Wool socks, 3 pairs   \n     EUR 12,99\n\
             \x20    Condition: New\n     Sold by: Sock Shop\n     Fulfilled by Amazon\n\n\
             \x20    Tea cup, fits 2 EUR coins   \n     EUR 7,01\n\
             \x20    Sold by: Amazon EU S.a.r.L.\n\n\n\
             \x20    Order Total Including VAT:                      EUR 20,00\n\n\
             {RULE}\n\n\
             \x20    Arriving:\n          Friday, 5 June\n\
             Shipment 2 of 2\n\
             Ordered item(s):\n\
             \x20    Desk lamp   \n     EUR 1.234,50\n\
             \x20    Sold by: Amazon EU S.a.r.L.\n\n\
             \x20    Order Total Including VAT:                      EUR 1.234,50\n\n\
             {RULE}\n\
             Need to make changes to your order? Visit our Help page.\n\
             We hope to see you again soon.\n"
        )
    }

    /// The older layout, in German, with the lines about an item running on
    /// into the next item.
    fn older_german_glued() -> String {
        format!(
            "Amazon.de Bestellbestätigung\n\
             \x20   Bestellung #302-3333333-3333333\n\
             Guten Tag,\n\
             \x20    Zustellung: \n          Donnerstag, 4 Juni\n\
             Bestellte(r) Artikel:Kaffeebohnen 1 kg, von €10 bis €20EUR 17,99\n\
             Zustand: NeuVerkauft von: Röster GmbHVersand durch AmazonMilchkanne, 350 mlEUR 12,01\n\
             Zustand: NeuVerkauft von: Kannen KG\n\
             Endbetrag inkl. USt.:              EUR 30,00\n\
             {RULE}\n\
             Wir freuen uns auf deinen nächsten Besuch!\n"
        )
    }

    /// The older layout with an order summary: the number again, the date,
    /// the figures before VAT and the payment method.
    fn older_summary(items: &str) -> String {
        format!(
            "Amazon.de Order Confirmation\n\
             Order #303-4444444-4444444\n\
             Hello,\n\
             \x20    Arriving:\n          Saturday, 13 February\n\
             {RULE}\n\
             Order summary\n\
             Order #303-4444444-4444444\n\
             Placed on 9. February 2021\n\
             {items}\
             ______________________________\n\
             \x20    Item Subtotal: EUR 10,00\n\
             \x20    Delivery and Handling: EUR 2,81\n\
             \x20    Subtotal before VAT.: EUR 12,81\n\
             \x20    VAT: EUR 0,69\n\
             \x20    Order Total Including VAT: EUR 13,50\n\
             \x20    Selected Payment Method:  Visa\n\
             {RULE}\n\
             We hope to see you again soon.\n"
        )
    }

    const SUMMARY_ITEMS: &str = "Ordered item(s):\n     Paperback book   \n     EUR 10,50\n     \
                                 Sold by: Amazon EU S.a.r.L.\n     Gift wrap: No\n";

    /// The newer layout: two orders, the second sent in two deliveries.
    const NEWER: &str = "Thanks for your order, Alex!\nOrdered\n\nDispatched\n\nDelivered\n\n\
        Arriving Monday\n\nAlex – Springfield\n\nOrder #\n304-5555555-5555555\n\n\
        View or edit order\n\
        https://www.amazon.de/your-orders/order-details?orderID=304-5555555-5555555\n\n\
        * Wool socks, 3 pairs\n  Quantity: 2\n  6.5 EUR\n\n\
        * Tea cup\n  in blue\n  Quantity: 1\n  168 EUR\n\n\nTotal\n181 EUR\n\n\
        Arriving tomorrow\n\nAlex – Springfield\n\nOrder #\n304-6666666-6666666\n\n\
        View or edit order\n\n* Notebook A5\n  Quantity: 1\n  3.99 EUR\n\n\
        Arriving Friday\n\nAlex – Springfield\n\nOrder #\n304-6666666-6666666\n\n\
        View or edit order\n\n* Pencil\n  Quantity: 1\n  1.01 EUR\n\n\nTotal\n5 EUR\n\n\n\
        Amazon.de is a trading name for a company in 1 Example Road.\n\nAmazon.de\n";

    #[test]
    fn numbers_as_amazon_writes_them() {
        for (text, expected) in [
            ("9,99", Some(999)),
            ("30.99", Some(3099)),
            ("49.9", Some(4990)),
            ("168", Some(16800)),
            ("1.234,50", Some(123450)),
            ("1,234.50", Some(123450)),
            ("1.234", Some(123400)),
            ("5.", Some(500)),
            ("1.23.4", None),
            ("12,3456", None),
        ] {
            assert_eq!(cents(text), expected, "{text}");
        }
    }

    #[test]
    fn amounts_in_each_layouts_form() {
        let found = |line, form| -> Vec<i64> {
            amounts(line, form)
                .unwrap()
                .iter()
                .map(|f| f.money.cents)
                .collect()
        };
        assert_eq!(found("TassenEUR 7,01", Form::CurrencyFirst), [701]);
        assert_eq!(found("Promotion: -EUR 3,99", Form::CurrencyFirst), [-399]);
        assert_eq!(
            found("von €10 bis €20EUR 17,99", Form::CurrencyFirst),
            [1799]
        );
        assert_eq!(found("6.5 EUR", Form::CurrencyLast), [650]);
        assert!(found("EUR 9,99", Form::CurrencyLast).is_empty());
        assert!(found("302-1234567-1234567", Form::CurrencyFirst).is_empty());
    }

    #[test]
    fn subjects_name_items() {
        assert_eq!(
            named("Ordered: 2 \u{2018}Tea \"cup\"\u{2019}"),
            Named::One {
                name: "Tea \"cup\"".into(),
                more: 0
            }
        );
        assert_eq!(named("Ordered: 1 item"), Named::Nothing);
        assert_eq!(named("Your Amazon.de order #1 of 1 item"), Named::Count(1));
    }

    #[test]
    fn dates_in_english_and_german() {
        assert_eq!(date("9. February 2021").as_deref(), Some("2021-02-09"));
        assert_eq!(
            date("on 1 Dezember 2026, 14:00").as_deref(),
            Some("2026-12-01")
        );
        assert_eq!(date("March 7, 2021").as_deref(), Some("2021-03-07"));
        assert_eq!(date("07.03.2021").as_deref(), Some("2021-03-07"));
        assert_eq!(date("31.13.2021"), None);
        assert_eq!(date("Monday, 1 June"), None);
    }

    #[test]
    fn older_layout_pairs_sections_with_the_listed_numbers() {
        let parsed = read(&older_two_orders(), None).unwrap();
        assert_eq!(parsed.event_date, None);
        assert_eq!(
            parsed.text,
            "Amazon.de\n\n\
             Order 301-1111111-1111111\n\
             Wool socks, 3 pairs: 12.99 EUR\n\
             Tea cup, fits 2 EUR coins: 7.01 EUR\n\
             Total: 20.00 EUR\n\n\
             Order 301-2222222-2222222\n\
             Desk lamp: 1234.50 EUR\n\
             Total: 1234.50 EUR\n\n"
        );
    }

    #[test]
    fn older_layout_in_german_with_lines_run_together() {
        let parsed = read(&older_german_glued(), None).unwrap();
        assert_eq!(
            parsed.text,
            "Amazon.de\nOrder 302-3333333-3333333\n\
             Kaffeebohnen 1 kg, von €10 bis €20: 17.99 EUR\n\
             Milchkanne, 350 ml: 12.01 EUR\nTotal: 30.00 EUR\n"
        );
    }

    #[test]
    fn older_summary_gives_date_vat_and_payment() {
        let parsed = read(&older_summary(SUMMARY_ITEMS), None).unwrap();
        assert_eq!(parsed.event_date.as_deref(), Some("2021-02-09"));
        assert!(parsed.gaps.is_empty());
        assert_eq!(
            parsed.text,
            "Amazon.de\nOrder date: 2021-02-09\nOrder 303-4444444-4444444\n\
             Paperback book: 10.50 EUR\n\
             Item subtotal (before VAT): 10.00 EUR\n\
             Shipping (before VAT): 2.81 EUR\n\
             Subtotal before VAT: 12.81 EUR\n\
             VAT (included): 0.69 EUR\n\
             Total: 13.50 EUR\nPayment: Visa\n"
        );
    }

    #[test]
    fn newer_layout_with_quantities_and_deliveries() {
        let parsed = read(NEWER, None).unwrap();
        assert_eq!(parsed.event_date, None);
        assert_eq!(
            parsed.text,
            "Amazon.de\n\n\
             Order 304-5555555-5555555\n\
             Wool socks, 3 pairs, 2 at 6.50 EUR each: 13.00 EUR\n\
             Tea cup in blue: 168.00 EUR\n\
             Total: 181.00 EUR\n\n\
             Order 304-6666666-6666666\n\
             Notebook A5: 3.99 EUR\n\
             Pencil: 1.01 EUR\n\
             Total: 5.00 EUR\n\n"
        );
    }

    /// A failure's reason, which must quote nothing from the mail.
    fn reason(mail: &str) -> String {
        let reason = read(mail, None).unwrap_err();
        for content in ["30", "Wool", "Tea", "Alex", "EUR"] {
            assert!(!reason.contains(content), "{reason}");
        }
        reason
    }

    #[test]
    fn a_total_the_items_do_not_add_up_to_is_read_and_said() {
        // A coupon the mail does not show.
        let newer = NEWER.replace("Total\n181 EUR", "Total\n178.5 EUR");
        let parsed = read(&newer, None).unwrap();
        assert_eq!(parsed.gaps, [Gap::TotalDiffers]);
        assert!(
            parsed.text.contains(
                "Tea cup in blue: 168.00 EUR\n\
                 Total 178.50 EUR differs from the items (181.00 EUR) by -2.50 EUR; \
                 the mail does not say why\n\n"
            ),
            "{}",
            parsed.text
        );
        // The other order adds up and says so plainly.
        assert!(parsed.text.contains("Pencil: 1.01 EUR\nTotal: 5.00 EUR\n"));
        // Shipping the mail does not show; shipping it shows still counts.
        let older = older_two_orders().replace(
            "Including VAT:                      EUR 20,00\n",
            "Including VAT:                      EUR 23,99\n",
        );
        let parsed = read(&older, None).unwrap();
        assert!(parsed.text.contains(
            "Total 23.99 EUR differs from the items (20.00 EUR) by +3.99 EUR; \
             the mail does not say why\n"
        ));
        let shown = older_two_orders().replace(
            "Order Total Including VAT:                      EUR 20,00\n",
            "Delivery and Handling: EUR 3,99\nOrder Total Including VAT: EUR 23,99\n",
        );
        let parsed = read(&shown, None).unwrap();
        assert!(parsed.gaps.is_empty(), "{}", parsed.text);
        assert!(
            parsed
                .text
                .contains("Shipping: 3.99 EUR\nTotal: 23.99 EUR\n")
        );
    }

    #[test]
    fn figures_that_contradict_each_other_fail() {
        let older = older_summary(SUMMARY_ITEMS).replace("VAT: EUR 0,69", "VAT: EUR 0,70");
        assert_eq!(
            reason(&older),
            "order 1: the figures do not add up to the total"
        );
    }

    #[test]
    fn a_summary_without_items_is_read_with_its_figures() {
        let mail = older_summary("").replace(
            "Delivery and Handling: EUR 2,81\n",
            "Delivery and Handling: EUR 3,51\n     Promotion Applied:     -EUR 0,70\n",
        );
        let subjects = [
            (
                Some("Your Amazon.de order of \"Wool socks\" and 2 more item(s)"),
                "Items not listed in the mail; the subject names \"Wool socks\" and 2 more",
            ),
            (
                Some("Deine Amazon.de Bestellung von \"Socken\"."),
                "Items not listed in the mail; the subject names \"Socken\"",
            ),
            (
                Some("Ordered: \u{2018}Tea cup\u{2019} and \u{2066}1\u{2069} more item"),
                "Items not listed in the mail; the subject names \"Tea cup\" and 1 more",
            ),
            (
                Some("Your Amazon.de order #303-4444444-4444444 of 4 items"),
                "Items not listed in the mail; the subject says 4 items",
            ),
            (
                Some("Your Amazon.de order."),
                "Items not listed in the mail.",
            ),
            (None, "Items not listed in the mail."),
        ];
        for (subject, line) in subjects {
            let parsed = read(&mail, subject).unwrap();
            assert_eq!(parsed.gaps, [Gap::ItemsNotListed]);
            assert_eq!(
                parsed.text,
                format!(
                    "Amazon.de\nOrder date: 2021-02-09\nOrder 303-4444444-4444444\n\
                     {line}\n\
                     Item subtotal (before VAT): 10.00 EUR\n\
                     Shipping (before VAT): 3.51 EUR\n\
                     Discount: -0.70 EUR\n\
                     Subtotal before VAT: 12.81 EUR\n\
                     VAT (included): 0.69 EUR\n\
                     Total: 13.50 EUR\nPayment: Visa\n"
                ),
                "{subject:?}"
            );
        }
        // Without a total there is nothing to read.
        let no_total = older_summary("").replace("Order Total Including VAT: EUR 13,50\n", "");
        assert_eq!(reason(&no_total), "order 1: no total");
    }

    #[test]
    fn older_layout_quantity_before_the_name_is_for_one() {
        let mail = older_two_orders()
            .replace("Tea cup, fits 2 EUR coins", "3 x Tea cup")
            .replace("EUR 7,01", "EUR 2,00")
            .replace("Wool socks, 3 pairs", "1 x Wool socks")
            .replace("EUR 20,00", "EUR 18,99");
        let parsed = read(&mail, None).unwrap();
        assert!(parsed.gaps.is_empty(), "{}", parsed.text);
        assert!(
            parsed.text.contains(
                "Wool socks: 12.99 EUR\nTea cup, 3 at 2.00 EUR each: 6.00 EUR\n\
                 Total: 18.99 EUR\n"
            ),
            "{}",
            parsed.text
        );
    }

    #[test]
    fn sections_that_cannot_be_paired_fail() {
        let three = older_two_orders().replace(
            "Order #301-2222222-2222222\n",
            "Order #301-2222222-2222222\nOrder #301-3333333-3333333\n",
        );
        assert_eq!(reason(&three), "more order numbers than sections");
        let one = older_two_orders().replace("Order #301-2222222-2222222\n", "");
        assert_eq!(reason(&one), "more sections than order numbers");
    }

    #[test]
    fn layouts_it_does_not_know_fail() {
        let unknown_glue = older_german_glued().replace("Versand durch Amazon", "");
        assert_eq!(
            reason(&unknown_glue),
            "an item glued to the line about the one before"
        );
        let no_price = NEWER.replace("  3.99 EUR\n", "");
        assert_eq!(reason(&no_price), "an item without a price");
        let no_total = NEWER.replace("Total\n5 EUR", "");
        assert_eq!(reason(&no_total), "order 2: no total");
        let two_totals = NEWER.replace("Total\n5 EUR", "Total\n5 EUR\nTotal\n6 EUR");
        assert_eq!(
            reason(&two_totals),
            "order 2: a figure is given twice, differently"
        );
        assert_eq!(reason("Hello\n"), "no order");
        let two_prices = older_two_orders().replace("EUR 7,01", "EUR 7,01 EUR 7,01");
        assert_eq!(reason(&two_prices), "a line with several amounts");
        let unreadable = older_two_orders().replace("EUR 7,01", "EUR 7.0.1");
        assert_eq!(reason(&unreadable), "an amount that cannot be read");
        let quantity_line = older_two_orders().replace("EUR 7,01\n", "Qty: 1\nEUR 7,01\n");
        assert_eq!(
            reason(&quantity_line),
            "a quantity line in the older layout"
        );
        let before_number = NEWER.replacen("Order #\n304-5555555-5555555", "", 1);
        assert_eq!(reason(&before_number), "an item before any order number");
    }
}
