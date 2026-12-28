use crate::display;
use crate::{Reminder, reminder::get_reminders};
use anyhow::Result;
use pest::Parser;
use pest::iterators::Pair;
use pest_derive::Parser;
use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};
use tracing::debug;
use uuid::Uuid;

#[derive(Parser)]
#[grammar = "org.pest"]
pub struct OrgParser;

#[derive(Clone, Default)]
pub struct Context {} // TODO add attr

impl Context {
    #[must_use]
    pub const fn new() -> Self {
        Self {}
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Org {
    pub filename: Option<String>,
    pub id: Option<String>,
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contents: Vec<Row>,
    pub drawers: Vec<Drawer>,
    pub properties: Vec<Properties>,
    pub keywords: Vec<Keyword>,
    pub sections: Vec<Section>,
    pub scheduling: Vec<Scheduling>,
}

impl Org {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            filename: None,
            id: None,
            title: None,
            contents: Vec::new(),
            drawers: Vec::new(),
            properties: Vec::new(),
            keywords: Vec::new(),
            sections: Vec::new(),
            scheduling: Vec::new(),
        }
    }

    #[must_use]
    pub fn get_reminders(&self) -> Vec<Reminder> {
        let mut res = vec![];

        let config = crate::ReminderConfig::default();
        for sch in &self.scheduling {
            if let Some(mut reminders) = crate::reminder::convert_reminder_with_config(sch, &config)
            {
                res.append(&mut reminders);
            }
        }

        for sec in &self.sections {
            let mut reminders = get_reminders(sec);
            if !reminders.is_empty() {
                res.append(&mut reminders);
            }
        }
        res
    }

    #[must_use]
    pub fn get_hyperlinks(&self) -> Vec<(String, Option<String>)> {
        collect_hyperlinks(&self.contents, &self.sections)
    }

    #[must_use]
    pub const fn display(&self) -> display::OrgDisplay<'_> {
        display::OrgDisplay { inner: self }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, Eq)]
pub struct Pos {
    pub col: usize,
    pub line: usize,
}

impl Pos {
    pub const fn new(col: usize, line: usize) -> Self {
        Self { col, line }
    }
}

impl PartialEq for Pos {
    fn eq(&self, other: &Self) -> bool {
        self.col == other.col && self.line == other.line
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Keyword {
    pub pos: Pos,
    pub key: String,
    pub value: String,
}

impl Keyword {
    pub const fn display(&self) -> display::KeywordDisplay<'_> {
        display::KeywordDisplay { inner: self }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Properties {
    pub pos: Pos,
    pub children: Vec<Property>,
}

impl Properties {
    pub const fn display(&self) -> display::PropertiesDisplay<'_> {
        display::PropertiesDisplay { inner: self }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Property {
    pub pos: Pos,
    pub key: String,
    pub value: String,
}

impl Property {
    pub const fn display(&self) -> display::PropertyDisplay<'_> {
        display::PropertyDisplay { inner: self }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Drawer {
    pub pos: Pos,
    /// Leading spaces and tabs of the opening marker, independent of source positions.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub indent: String,
    pub name: String,
    pub children: Vec<Row>,
}

impl Drawer {
    pub const fn display(&self) -> display::DrawerDisplay<'_> {
        display::DrawerDisplay { inner: self }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Eq)]
pub enum Content {
    Text(Pos, String),
    Hyperlink(Pos, String, Option<String>),
}

impl Content {
    pub const fn display(&self) -> display::ContentDisplay<'_> {
        display::ContentDisplay { inner: self }
    }
}

impl PartialEq for Content {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Text(_, a), Self::Text(_, b)) => a == b,
            (Self::Hyperlink(_, link1, a), Self::Hyperlink(_, link2, b)) => {
                link1 == link2 && a == b
            }
            _ => false,
        }
    }
}

impl Hash for Content {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self {
            Self::Text(_, text) => {
                state.write(&[1]);
                state.write(text.as_bytes());
                text.hash(state);
            }
            Self::Hyperlink(_, link, desc) => {
                state.write(&[2]);
                state.write(link.as_bytes());
                desc.hash(state);
            }
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct CodeBlock {
    pub pos: Pos,
    pub language: String,
    pub body: String,
}

/// Checkbox state for list items
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum CheckboxState {
    Unchecked,
    Checked,
    Partial,
}

/// Kind of list item
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum ListKind {
    Unordered,
    Ordered,
    Description,
}

/// A single list item
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ListItem {
    pub pos: Pos,
    pub indent: usize,
    pub bullet: String,
    pub checkbox: Option<CheckboxState>,
    pub kind: ListKind,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description_term: Option<String>,
}

impl Default for ListItem {
    fn default() -> Self {
        Self {
            pos: Pos::default(),
            indent: 0,
            bullet: String::new(),
            checkbox: None,
            kind: ListKind::Unordered,
            text: String::new(),
            description_term: None,
        }
    }
}

/// A plain list containing multiple items
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct PlainList {
    pub pos: Pos,
    pub items: Vec<ListItem>,
}

impl PlainList {
    pub const fn display(&self) -> display::PlainListDisplay<'_> {
        display::PlainListDisplay { inner: self }
    }
}

/// A row in a table, either a standard data row or a horizontal rule (separator)
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum TableRow {
    Standard(Vec<String>),
    Rule,
}

/// A table containing multiple rows
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Table {
    pub pos: Pos,
    pub rows: Vec<TableRow>,
}

impl Table {
    pub const fn display(&self) -> display::TableDisplay<'_> {
        display::TableDisplay { inner: self }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Row {
    pub pos: Pos,
    pub contents: Vec<Content>,
}

impl Row {
    pub const fn display(&self) -> display::RowDisplay<'_> {
        display::RowDisplay { inner: self }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Section {
    pub pos: Pos,
    pub id: String,
    pub headline_symbol: String,
    pub todo_status: Option<String>,
    pub priority: Option<String>,
    pub title: String,
    pub tags: Vec<String>,
    pub drawers: Vec<Drawer>,
    pub properties: Vec<Properties>,
    pub keywords: Vec<Keyword>,
    pub contents: Vec<Row>,
    pub code_blocks: Vec<CodeBlock>,
    pub lists: Vec<PlainList>,
    pub tables: Vec<Table>,
    pub sections: Vec<Section>,
    pub scheduling: Vec<Scheduling>,
}

impl Section {
    pub fn get_hyperlinks(&self) -> Vec<(String, Option<String>)> {
        collect_hyperlinks(&self.contents, &self.sections)
    }

    pub const fn display(&self) -> display::SectionDisplay<'_> {
        display::SectionDisplay { inner: self }
    }
}

fn collect_hyperlinks(rows: &[Row], sections: &[Section]) -> Vec<(String, Option<String>)> {
    let mut links = Vec::new();
    let mut pending = vec![(rows, sections)];
    while let Some((rows, children)) = pending.pop() {
        for content in rows.iter().flat_map(|row| &row.contents) {
            if let Content::Hyperlink(_, target, description) = content {
                links.push((target.clone(), description.clone()));
            }
        }
        pending.extend(
            children
                .iter()
                .rev()
                .map(|s| (s.contents.as_slice(), s.sections.as_slice())),
        );
    }
    links
}

impl Default for Section {
    fn default() -> Self {
        Self {
            pos: Pos::default(),
            id: Uuid::new_v4().to_string(),
            headline_symbol: String::default(),
            todo_status: None,
            priority: None,
            title: String::default(),
            tags: Vec::default(),
            drawers: Vec::default(),
            properties: Vec::default(),
            keywords: Vec::default(),
            contents: Vec::default(),
            code_blocks: Vec::default(),
            lists: Vec::default(),
            tables: Vec::default(),
            sections: Vec::default(),
            scheduling: Vec::default(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Eq)]
pub enum Scheduling {
    Scheduled(Pos, String, String),
    Deadline(Pos, String, String),
}

impl Scheduling {
    pub const fn display(&self) -> display::SchedulingDisplay<'_> {
        display::SchedulingDisplay { inner: self }
    }
}

impl PartialEq for Scheduling {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Scheduled(_, t1, a), Self::Scheduled(_, t2, b)) => t1 == t2 && a == b,
            (Self::Deadline(_, t1, a), Self::Deadline(_, t2, b)) => t1 == t2 && a == b,
            _ => false,
        }
    }
}

impl Hash for Scheduling {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self {
            Self::Scheduled(_, title, data) => {
                state.write(&[1]);
                state.write(title.as_bytes());
                data.hash(state);
            }
            Self::Deadline(_, title, data) => {
                state.write(&[2]);
                state.write(title.as_bytes());
                data.hash(state);
            }
        }
    }
}

fn parse_properties(_ctx: &mut Context, pair: Pair<'_, Rule>) -> Properties {
    let mut properties: Properties = Properties::default();
    let (line, col) = pair.line_col();
    properties.pos = Pos::new(col, line);

    for pair in pair.into_inner() {
        let mut prop: Property = Property::default();

        for pair in pair.into_inner() {
            match pair.as_rule() {
                Rule::property_key => {
                    let (line, col) = pair.line_col();
                    prop.key = pair.as_str().to_string();
                    prop.pos = Pos::new(col, line);
                }
                Rule::property_value => {
                    prop.value = pair.as_str().to_string();
                }
                _ => {}
            }
        }
        properties.children.push(prop);
    }
    properties
}

fn parse_drawer(_ctx: &mut Context, pair: Pair<'_, Rule>) -> Drawer {
    let mut drawer: Drawer = Drawer::default();
    let (line, col) = pair.line_col();
    let indent = pair
        .as_str()
        .bytes()
        .take_while(|b| matches!(b, b' ' | b'\t'))
        .count();
    drawer.pos = Pos::new(col + indent, line);
    drawer.indent = pair.as_str()[..indent].to_owned();

    // Keep one complete row per physical line. Tokenizing just the text
    // fragments drops leading timestamps, whitespace and blank lines.
    let mut lines = pair.as_str().lines();
    lines.next(); // opening marker
    lines.next_back(); // closing marker
    for (index, text) in lines.enumerate() {
        let pos = Pos::new(1, line + index + 1);
        drawer.children.push(Row {
            pos: pos.clone(),
            contents: vec![Content::Text(pos, text.to_owned())],
        });
    }
    if let Some(name) = pair.into_inner().find(|p| p.as_rule() == Rule::drawer_name) {
        drawer.name = name.as_str().to_owned();
    }
    drawer
}

fn parse_keyword(_ctx: &mut Context, pair: Pair<'_, Rule>) -> Keyword {
    let mut kw: Keyword = Keyword::default();

    for pair in pair.into_inner() {
        match pair.as_rule() {
            Rule::keyword_key => {
                let (line, col) = pair.line_col();
                kw.key = pair.as_str().to_string();
                kw.pos = Pos::new(col, line);
            }
            Rule::keyword_value => {
                kw.value = pair.as_str().to_string();
            }
            _ => {
                debug!("Unexpected keyword rule: {:?}", pair.as_rule());
            }
        }
    }
    kw
}

fn parse_list_item(pair: Pair<'_, Rule>) -> ListItem {
    let mut item = ListItem::default();
    let (line, col) = pair.line_col();
    item.pos = Pos::new(col, line);

    // Calculate indent from leading whitespace
    let raw = pair.as_str();
    item.indent = raw.len() - raw.trim_start().len();

    for inner in pair.into_inner() {
        match inner.as_rule() {
            Rule::list_bullet_unordered => {
                item.bullet = inner.as_str().to_string();
                item.kind = ListKind::Unordered;
            }
            Rule::list_bullet_ordered => {
                item.bullet = inner.as_str().to_string();
                item.kind = ListKind::Ordered;
            }
            Rule::checkbox => {
                if let Some(state) = inner.into_inner().next() {
                    item.checkbox = Some(match state.as_str() {
                        "X" => CheckboxState::Checked,
                        "-" => CheckboxState::Partial,
                        _ => CheckboxState::Unchecked,
                    });
                }
            }
            Rule::list_description_term => {
                item.description_term = Some(inner.as_str().to_string());
                item.kind = ListKind::Description;
            }
            Rule::list_description_body => {
                item.text = inner.as_str().to_string();
            }
            Rule::list_item_text => {
                item.text = inner.as_str().to_string();
            }
            _ => {}
        }
    }
    item
}

fn parse_plain_list(pair: Pair<'_, Rule>) -> PlainList {
    let mut list = PlainList::default();
    let (line, col) = pair.line_col();
    list.pos = Pos::new(col, line);

    for inner in pair.into_inner() {
        if inner.as_rule() == Rule::list_item {
            list.items.push(parse_list_item(inner));
        }
    }
    list
}

fn parse_table(pair: Pair<'_, Rule>) -> Table {
    let mut table = Table::default();
    let (line, col) = pair.line_col();
    table.pos = Pos::new(col, line);

    for inner in pair.into_inner() {
        match inner.as_rule() {
            Rule::table_row => {
                let mut cells = Vec::new();
                let row_str = inner.as_str().trim_end();
                let ends_with_pipe = row_str.ends_with('|');

                for cell in inner.into_inner() {
                    if cell.as_rule() == Rule::table_cell {
                        cells.push(cell.as_str().trim().to_string());
                    }
                }

                // Pestの貪欲パースにより、末尾が '|' の場合は余分な空セルが生成されるため取り除く
                if ends_with_pipe && cells.last().map(|s| s.as_str()) == Some("") {
                    cells.pop();
                }

                table.rows.push(TableRow::Standard(cells));
            }
            Rule::table_hrule => {
                table.rows.push(TableRow::Rule);
            }
            _ => {}
        }
    }
    table
}

fn parse_src_block(pair: Pair<'_, Rule>) -> CodeBlock {
    let mut code_block = CodeBlock::default();
    let (line, col) = pair.line_col();
    code_block.pos = Pos::new(col, line);

    for pair in pair.into_inner() {
        match pair.as_rule() {
            Rule::src_block_lang => {
                code_block.language = pair.as_str().trim().to_string();
            }
            Rule::src_block_body => {
                code_block.body = pair.as_str().to_string();
            }
            _ => {}
        }
    }
    code_block
}

// Keep both endpoints of a range and the byte span of the enclosing brackets.
fn stamp_span(item: Pair<'_, Rule>) -> Option<pest::Span<'_>> {
    let end = item.as_span().end();
    let first = item.into_inner().next()?.as_span();
    pest::Span::new(first.get_input(), first.start(), end)
}

fn parse_scheduling_items(
    pair: Pair<'_, Rule>,
    title: &str,
    rows: &mut Vec<Row>,
) -> Vec<Scheduling> {
    let mut items = Vec::new();
    for item in pair.into_inner() {
        let kind = item.as_rule();
        if kind == Rule::closed {
            // CLOSED is displayed but never triggers an active reminder.
            let (line, col) = item.line_col();
            rows.push(crate::inline::parse_row(item.as_str(), line, col));
        } else if let Some(span) = stamp_span(item) {
            let (line, col) = span.start_pos().line_col();
            let stamp = span.as_str();
            let value = &stamp[1..stamp.len() - 1];
            if !value.is_empty() {
                let build = if matches!(kind, Rule::scheduled | Rule::simple_scheduled) {
                    Scheduling::Scheduled
                } else {
                    Scheduling::Deadline
                };
                items.push(build(
                    Pos::new(col + 1, line),
                    title.to_owned(),
                    value.to_owned(),
                ));
            }
        }
    }
    items
}

// Org attaches a property drawer directly to its heading, optionally after a planning line.
fn is_heading_drawer(heading: usize, drawer: usize, section: &str) -> bool {
    drawer == heading + 1
        || (drawer == heading + 2 && section.lines().nth(1).is_some_and(has_planning_prefix))
}

/// Recognize the same planning prefixes used for heading drawer attachment.
pub fn has_planning_prefix(line: &str) -> bool {
    line.trim_start_matches([' ', '\t'])
        .split_once(':')
        .is_some_and(|(key, _)| {
            ["SCHEDULED", "DEADLINE", "CLOSED"]
                .iter()
                .any(|name| key.eq_ignore_ascii_case(name))
        })
}

/// Validate both ends of an active timestamp or range before writing it.
pub fn valid_edit_timestamp(value: &str) -> bool {
    let Ok(pairs) = OrgParser::parse(Rule::edit_timestamp, value) else {
        return false;
    };
    pairs.flatten().all(|pair| match pair.as_rule() {
        Rule::stamp_date => jiff::civil::Date::strptime("%F", pair.as_str()).is_ok(),
        Rule::stamp_time => jiff::civil::Time::strptime("%H:%M", pair.as_str()).is_ok(),
        _ => true,
    })
}

/// Byte ranges of editable active timestamps in a complete planning line.
/// CLOSED belongs to the line but is never an editable active timestamp.
pub fn planning_fields(line: &str) -> Option<Vec<(&str, std::ops::Range<usize>)>> {
    let planning = OrgParser::parse(Rule::planning_line, line)
        .ok()?
        .next()?
        .into_inner()
        .next()?;
    let mut fields = Vec::new();
    for item in planning.into_inner() {
        if item.as_rule() != Rule::closed {
            let (key, _) = item.as_str().split_once(':')?;
            let span = stamp_span(item)?;
            fields.push((key, span.start()..span.end()));
        }
    }
    Some(fields)
}

#[allow(clippy::too_many_lines)]
fn parse_section(ctx: &mut Context, pair: Pair<'_, Rule>) -> Section {
    let mut section: Section = Section::default();
    let (line, col) = pair.line_col();
    section.pos = Pos::new(col, line);
    let section_text = pair.as_str();

    for pair in pair.into_inner() {
        match pair.as_rule() {
            Rule::headline => {
                let hl = pair.as_str();
                if let Ok(parsed) = OrgParser::parse(Rule::headline, hl) {
                    for pair in parsed {
                        for pair in pair.into_inner() {
                            match pair.as_rule() {
                                Rule::headline_symbol => {
                                    section.headline_symbol = pair.as_str().to_string();
                                }
                                Rule::todo_status => {
                                    section.todo_status = Some(pair.as_str().to_string());
                                }
                                Rule::priority => {
                                    if let Some(inner) = pair.into_inner().next() {
                                        section.priority = Some(inner.as_str().to_string());
                                    }
                                }
                                Rule::headline_title => {
                                    section.title = pair.as_str().to_string();
                                }
                                Rule::tags => {
                                    for inner in pair.into_inner() {
                                        section.tags.push(inner.as_str().to_string());
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            Rule::properties => {
                let props = parse_properties(ctx, pair);
                if is_heading_drawer(line, props.pos.line, section_text)
                    && let Some(prop) = props
                        .children
                        .iter()
                        .rfind(|p| p.key.eq_ignore_ascii_case("id"))
                {
                    section.id = prop.value.trim_matches([' ', '\t']).to_owned();
                }
                section.properties.push(props);
            }
            Rule::drawer => {
                let drawer = parse_drawer(ctx, pair);
                section.drawers.push(drawer);
            }
            Rule::keyword => {
                let kw = parse_keyword(ctx, pair);
                section.keywords.push(kw);
            }
            Rule::scheduling | Rule::simple_scheduling => {
                let schedulings =
                    parse_scheduling_items(pair, &section.title, &mut section.contents);
                section.scheduling.extend(schedulings);
            }
            Rule::section_text_block => {
                let (line, col) = pair.line_col();
                section
                    .contents
                    .push(crate::inline::parse_row(pair.as_str(), line, col));
            }
            Rule::src_block => {
                let code_block = parse_src_block(pair);
                section.code_blocks.push(code_block);
            }
            Rule::plain_list => {
                let list = parse_plain_list(pair);
                section.lists.push(list);
            }
            Rule::table => {
                let table = parse_table(pair);
                section.tables.push(table);
            }
            Rule::section => {
                let sec = parse_section(ctx, pair);
                section.sections.push(sec);
            }
            _ => {
                debug!("FIXME {:?}", pair);
            }
        }
    }

    section
}

fn headline_level(section: &Section) -> usize {
    let level = section
        .headline_symbol
        .chars()
        .take_while(|c| *c == '*')
        .count();
    level.max(1)
}

fn rebuild_section_hierarchy(sections: Vec<Section>) -> Vec<Section> {
    let mut roots = Vec::new();
    let mut pending: Vec<Section> = Vec::new();
    // Finish children before their parent. Actual star counts matter when levels are skipped.
    for section in sections {
        while pending
            .last()
            .is_some_and(|parent| headline_level(parent) >= headline_level(&section))
        {
            finish_section(&mut pending, &mut roots);
        }
        pending.push(section);
    }
    while !pending.is_empty() {
        finish_section(&mut pending, &mut roots);
    }
    roots
}

fn finish_section(pending: &mut Vec<Section>, roots: &mut Vec<Section>) {
    let section = pending.pop().expect("an open section");
    if let Some(parent) = pending.last_mut() {
        parent.sections.push(section);
    } else {
        roots.push(section);
    }
}

/// Parse org-mode content into an Org structure
///
/// # Errors
///
/// Returns an error if the content cannot be parsed according to org-mode syntax rules
pub fn parse(ctx: &mut Context, content: &str) -> Result<Org> {
    let mut org = Org::default();
    // Pest counts LF when reporting source positions; Org also permits a lone CR.
    let normalized;
    let content = if content
        .match_indices('\r')
        .any(|(i, _)| content.as_bytes().get(i + 1) != Some(&b'\n'))
    {
        normalized = content.replace("\r\n", "\n").replace('\r', "\n");
        normalized.as_str()
    } else {
        content
    };
    let mut pairs = OrgParser::parse(Rule::org, content)?;
    if let Some(pair) = pairs.next() {
        for pair in pair.into_inner() {
            match pair.as_rule() {
                Rule::preamble_text => {
                    let (line, col) = pair.line_col();
                    org.contents
                        .push(crate::inline::parse_row(pair.as_str(), line, col));
                }
                Rule::preamble_block => {
                    let (line, col) = pair.line_col();
                    let pos = Pos::new(col, line);
                    org.contents.push(Row {
                        pos: pos.clone(),
                        contents: vec![Content::Text(
                            pos,
                            pair.as_str().trim_end_matches(['\r', '\n']).to_owned(),
                        )],
                    });
                }
                Rule::properties => {
                    let props = parse_properties(ctx, pair);
                    for prop in &props.children {
                        if prop.key.eq_ignore_ascii_case("id") {
                            org.id = Some(prop.value.trim_matches([' ', '\t']).to_owned());
                        }
                    }
                    org.properties.push(props);
                }
                Rule::drawer => {
                    let drawer = parse_drawer(ctx, pair);
                    org.drawers.push(drawer);
                }
                Rule::keyword => {
                    let kw = parse_keyword(ctx, pair);
                    if kw.key.to_lowercase() == "title" {
                        org.title = Some(kw.value.to_string());
                    }
                    org.keywords.push(kw);
                }
                Rule::scheduling | Rule::simple_scheduling => {
                    // For root-level scheduling, use the org's title if available, otherwise an empty string
                    let title_or_description = org.title.clone().unwrap_or_default();
                    let schedulings =
                        parse_scheduling_items(pair, &title_or_description, &mut org.contents);
                    org.scheduling.extend(schedulings);
                }
                Rule::section => {
                    let sec = parse_section(ctx, pair); // TODO parse src block
                    org.sections.push(sec);
                }
                _ => {
                    debug!("! {:?}", pair);
                }
            }
        }
    }

    org.sections = rebuild_section_hierarchy(org.sections);

    Ok(org)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pest::Parser;

    fn init() {
        let _ = tracing_subscriber::fmt::try_init();
    }

    #[test]
    fn test_rule_active_time_quote() {
        init();
        let content = "<2023-12-11 Mon 07:09>";
        let pairs =
            OrgParser::parse(Rule::active_time_quoted, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            println!("{pair:?}");
        }
    }

    #[test]
    fn test_rule_scheduled() {
        init();
        let content = "SCHEDULED: <2023-12-11 Mon 07:09>";
        let pairs = OrgParser::parse(Rule::scheduled, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            assert_eq!(Rule::scheduled, pair.as_rule());
            for pair in pair.into_inner() {
                assert_eq!(Rule::active_time_quoted, pair.as_rule());
                // println!("{:?}", pair);
            }
        }
    }

    #[test]
    fn test_rule_inactive_time_quote() {
        init();
        let content = "[2023-12-11 Mon 07:09]";
        let pairs = OrgParser::parse(Rule::inactive_time_quoted, content)
            .unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            println!("{pair:?}");
        }
    }

    #[test]
    fn test_rule_headline() {
        init();
        let pairs = OrgParser::parse(Rule::headline, "** TODO 日 本 語  :abc:")
            .unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            for inner_pair in pair.into_inner() {
                let s = inner_pair.as_str();
                match inner_pair.as_rule() {
                    Rule::headline_symbol => {
                        assert_eq!("**", s);
                    }
                    Rule::headline_title => {
                        assert_eq!("日 本 語  ", s);
                    }
                    Rule::tags => {
                        for (i, inner_pair) in inner_pair.into_inner().enumerate() {
                            match i {
                                0 => {
                                    assert_eq!("abc", inner_pair.as_str());
                                }
                                1 => {
                                    assert_eq!("def", inner_pair.as_str());
                                }
                                _ => {
                                    debug!("{:?}", inner_pair);
                                }
                            }
                        }
                    }
                    _ => {
                        println!("{inner_pair:?}");
                    }
                }
            }
        }
    }

    // drawer tests
    #[test]
    fn test_rule_property_start() {
        init();
        let content = r":PROPERTIES:";
        let pairs =
            OrgParser::parse(Rule::property_start, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            debug!("{:?}", pair);
        }
        let content = r":properties:";
        let pairs =
            OrgParser::parse(Rule::property_start, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            debug!("{:?}", pair);
        }
    }

    #[test]
    fn test_rule_property_end() {
        init();
        let content = r":END:";
        let pairs =
            OrgParser::parse(Rule::property_end, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            debug!("{:?}", pair);
        }
        let content = r":end:";
        let pairs =
            OrgParser::parse(Rule::property_end, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            debug!("{:?}", pair);
        }
    }

    #[test]
    fn test_rule_property() {
        init();

        let content = r":ID:   :value   ";
        let pairs = OrgParser::parse(Rule::property, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            for pair in pair.into_inner() {
                match pair.as_rule() {
                    Rule::property_key => {
                        assert_eq!("ID", pair.as_str());
                    }
                    Rule::property_value => {
                        assert_eq!(":value   ", pair.as_str());
                    }
                    _ => {}
                }
            }
        }
    }

    #[test]
    fn test_rule_property_timestamp() {
        init();
        let content = ":CREATED:    <2023-12-11 Mon 07:09>";
        let pairs = OrgParser::parse(Rule::property, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            for pair in pair.into_inner() {
                match pair.as_rule() {
                    Rule::property_key => {
                        assert_eq!("CREATED", pair.as_str());
                    }
                    Rule::property_value => {
                        assert_eq!("<2023-12-11 Mon 07:09>", pair.as_str());
                    }
                    _ => {}
                }
            }
        }
    }

    #[test]
    fn test_rule_properties() {
        init();

        let content = r":PROPERTIES:
:ID:   :value
:ID:     :value
:END:
";
        let pairs = OrgParser::parse(Rule::properties, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            for pair in pair.into_inner() {
                for pair in pair.into_inner() {
                    match pair.as_rule() {
                        Rule::property_key => {
                            assert_eq!("ID", pair.as_str());
                        }
                        Rule::property_value => {
                            assert_eq!(":value", pair.as_str());
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    #[test]
    fn test_rule_drawer_start() {
        init();
        let content = ":LOGBOOK:";
        let pairs =
            OrgParser::parse(Rule::drawer_start, content).unwrap_or_else(|e| panic!("{}", e));
        debug!("{:?}", pairs.len());
        assert!(!pairs.is_empty());
        for pair in pairs {
            match pair.as_rule() {
                Rule::drawer_start => {
                    let name = pair.as_str();
                    debug!("{:?}", name);
                }
                _ => {
                    debug!("{:?}", pair.as_rule());
                }
            }
        }
        let content = ":logbook:";
        let pairs =
            OrgParser::parse(Rule::drawer_start, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            debug!("{:?}", pair);
        }
    }

    #[test]
    fn test_rule_drawer_end() {
        init();
        let content = ":END:";
        let pairs = OrgParser::parse(Rule::drawer_end, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            debug!("{:?}", pair);
        }
        let content = ":end:";
        let pairs = OrgParser::parse(Rule::drawer_end, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            debug!("{:?}", pair);
        }
    }

    #[test]
    fn test_rule_drawer_contents() {
        init();
        let content = " <2023-12-26 Tue 08:02> [2023-12-26 Tue 09:02] abc def";
        let pairs =
            OrgParser::parse(Rule::drawer_contents, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            for (i, pair) in pair.into_inner().enumerate() {
                match pair.as_rule() {
                    Rule::active_time_quoted => {
                        assert_eq!(0, i);
                        assert_eq!("<2023-12-26 Tue 08:02>", pair.as_str());
                    }
                    Rule::inactive_time_quoted => {
                        assert_eq!(1, i);
                        assert_eq!("[2023-12-26 Tue 09:02]", pair.as_str());
                    }
                    Rule::drawer_content => {
                        assert_eq!(2, i);
                        assert_eq!("abc def", pair.as_str());
                    }
                    _ => {
                        debug!("*** {:?}", pair);
                    }
                }
            }
        }
    }

    #[test]
    fn test_rule_drawer_all() {
        init();

        let content = r":LOGBOOK:
[1 abc def] :abc:
:END:
";
        let pairs = OrgParser::parse(Rule::drawer, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            let pairs = pair.into_inner();
            assert!(!pairs.is_empty());
            for pair in pairs {
                // debug!("** {:?}", pair);
                match pair.as_rule() {
                    Rule::drawer_name => {
                        assert_eq!("LOGBOOK", pair.as_str());
                    }
                    Rule::drawer_contents => {
                        for pair in pair.into_inner() {
                            match pair.as_rule() {
                                Rule::drawer_content => {
                                    assert_eq!(":abc:", pair.as_str());
                                }
                                Rule::inactive_time_quoted => {
                                    assert_eq!("[1 abc def]", pair.as_str());
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    // keyword tests
    #[test]
    fn test_rule_keyword() {
        init();

        let content = "#+TODO: TODO(t) | DONE(d)";
        let pairs = OrgParser::parse(Rule::keyword, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            for pair in pair.into_inner() {
                match pair.as_rule() {
                    Rule::keyword_key => {
                        assert_eq!("TODO", pair.as_str());
                    }
                    Rule::keyword_value => {
                        assert_eq!("TODO(t) | DONE(d)", pair.as_str());
                    }
                    _ => {}
                }
            }
        }
    }

    #[test]
    fn test_rule_options_keyword() {
        init();

        let content = "#+OPTIONS: ^:nil";
        let pairs = OrgParser::parse(Rule::keyword, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            for pair in pair.into_inner() {
                match pair.as_rule() {
                    Rule::keyword_key => {
                        assert_eq!("OPTIONS", pair.as_str());
                    }
                    Rule::keyword_value => {
                        assert_eq!("^:nil", pair.as_str());
                    }
                    _ => {}
                }
            }
        }
    }

    // tags tests
    #[test]
    fn test_rule_tags() {
        init();

        let content = ":abc:def:";
        let pairs = OrgParser::parse(Rule::tags, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            for (i, pair) in pair.into_inner().enumerate() {
                match pair.as_rule() {
                    Rule::tag => match i {
                        0 => {
                            assert_eq!("abc", pair.as_str());
                        }
                        1 => {
                            assert_eq!("def", pair.as_str());
                        }
                        _ => {
                            println!("{i:?} {pair:?}");
                        }
                    },
                    _ => {
                        println!("{pair:?} ");
                    }
                }
            }
        }
    }

    // section tests
    #[test]
    fn test_rule_section() {
        init();

        let content = r"* TEST
:PROPERTIES:
:ID:   :value1
:END:

ABCDEF

";
        let pairs = OrgParser::parse(Rule::section, content).unwrap_or_else(|e| panic!("{}", e));

        for pair in pairs {
            for (i, pair) in pair.into_inner().enumerate() {
                match pair.as_rule() {
                    Rule::headline => {
                        for pair in pair.into_inner() {
                            match pair.as_rule() {
                                Rule::headline_symbol => {
                                    assert_eq!("*", pair.as_str());
                                }
                                Rule::headline_title => {
                                    assert_eq!("TEST", pair.as_str());
                                }
                                _ => {
                                    // println!("!!! {:?}", pair);
                                    panic!("Unexpected rule: {:?}", pair.as_rule())
                                }
                            }
                        }
                    }
                    Rule::section_text_block => {
                        if i == 2 {
                            assert_eq!("ABCDEF", pair.as_str());
                        } else if i == 3 {
                            assert_eq!("", pair.as_str());
                        }
                    }
                    Rule::properties => {
                        for pair in pair.into_inner() {
                            for pair in pair.into_inner() {
                                match pair.as_rule() {
                                    Rule::property_key => {
                                        assert_eq!("ID", pair.as_str());
                                    }
                                    Rule::property_value => {
                                        assert_eq!(":value1", pair.as_str());
                                    }
                                    _ => {
                                        debug!("!!! {:?}", pair);
                                    }
                                }
                            }
                        }
                    }
                    _ => {
                        debug!("! {:?}", pair);
                    }
                }
            }
        }
    }

    // org tests
    #[test]
    fn test_rule_org() {
        init();

        let content = r":PROPERTIES:
:ID:   value
:END:
#+TITLE: title

* TEST1
:PROPERTIES:
:ID:   value1
:CREATED: <2023-12-26 Tue 08:02>
:END:
Content1

* test2
:PROPERTIES:
:ID:   value2
:END:
Content2

";
        let pairs = OrgParser::parse(Rule::org, content).unwrap_or_else(|e| panic!("{}", e));

        for pair in pairs {
            for (i, pair) in pair.into_inner().enumerate() {
                match pair.as_rule() {
                    Rule::properties => {
                        for pair in pair.into_inner() {
                            for pair in pair.into_inner() {
                                match pair.as_rule() {
                                    Rule::property_key => {
                                        assert_eq!("ID", pair.as_str());
                                    }
                                    Rule::property_value => {
                                        assert_eq!("value", pair.as_str());
                                    }
                                    _ => panic!("Unexpected property rule: {:?}", pair.as_rule()),
                                }
                            }
                        }
                    }
                    Rule::keyword => {
                        for pair in pair.into_inner() {
                            match pair.as_rule() {
                                Rule::keyword_key => {
                                    assert_eq!("TITLE", pair.as_str());
                                }
                                Rule::keyword_value => {
                                    assert_eq!("title", pair.as_str());
                                }
                                _ => {
                                    panic!("Unexpected rule: {:?}", pair.as_rule());
                                }
                            }
                        }
                    }
                    Rule::section => match i {
                        2 => {
                            // * TEST1
                            // :PROPERTIES:
                            // :ID:   value1
                            // :CREATED: <2023-12-26 Tue 08:02>
                            // :END:
                            // Content1

                            for (i, pair) in pair.into_inner().enumerate() {
                                match pair.as_rule() {
                                    Rule::headline => {
                                        for pair in pair.into_inner() {
                                            match pair.as_rule() {
                                                Rule::headline_symbol => {
                                                    assert_eq!("*", pair.as_str());
                                                }
                                                Rule::headline_title => {
                                                    assert_eq!("TEST1", pair.as_str());
                                                }
                                                _ => {
                                                    panic!("Unexpected rule: {:?}", pair.as_rule());
                                                }
                                            }
                                        }
                                    }
                                    Rule::section_text_block => {
                                        if i == 2 {
                                            assert_eq!("Content1", pair.as_str());
                                        } else if i == 3 {
                                            assert_eq!("", pair.as_str());
                                        }
                                    }
                                    Rule::properties => {
                                        for (i, pair) in pair.into_inner().enumerate() {
                                            for pair in pair.into_inner() {
                                                match i {
                                                    0 => match pair.as_rule() {
                                                        Rule::property_key => {
                                                            assert_eq!("ID", pair.as_str());
                                                        }
                                                        Rule::property_value => {
                                                            assert_eq!("value1", pair.as_str());
                                                        }
                                                        _ => panic!(
                                                            "Unexpected property rule: {:?}",
                                                            pair.as_rule()
                                                        ),
                                                    },
                                                    1 => match pair.as_rule() {
                                                        Rule::property_key => {
                                                            assert_eq!("CREATED", pair.as_str());
                                                        }
                                                        Rule::property_value => {
                                                            assert_eq!(
                                                                "<2023-12-26 Tue 08:02>",
                                                                pair.as_str()
                                                            );
                                                        }
                                                        _ => panic!(
                                                            "Unexpected property rule: {:?}",
                                                            pair.as_rule()
                                                        ),
                                                    },
                                                    _ => panic!("Unexpected property index: {}", i),
                                                }
                                            }
                                        }
                                    }

                                    _ => {
                                        panic!("Unexpected rule: {:?}", pair.as_rule());
                                    }
                                }
                            }
                        }
                        3 => {
                            for (i, pair) in pair.into_inner().enumerate() {
                                match pair.as_rule() {
                                    Rule::headline => {
                                        for pair in pair.into_inner() {
                                            match pair.as_rule() {
                                                Rule::headline_symbol => {
                                                    assert_eq!("*", pair.as_str());
                                                }
                                                Rule::headline_title => {
                                                    assert_eq!("test2", pair.as_str());
                                                }
                                                _ => {
                                                    panic!("Unexpected rule: {:?}", pair.as_rule());
                                                }
                                            }
                                        }
                                    }
                                    Rule::section_text_block => {
                                        if i == 2 {
                                            assert_eq!("Content2", pair.as_str());
                                        } else if i == 3 {
                                            assert_eq!("", pair.as_str());
                                        }
                                    }
                                    Rule::properties => {
                                        for (i, pair) in pair.into_inner().enumerate() {
                                            for pair in pair.into_inner() {
                                                match i {
                                                    0 => match pair.as_rule() {
                                                        Rule::property_key => {
                                                            assert_eq!("ID", pair.as_str());
                                                        }
                                                        Rule::property_value => {
                                                            assert_eq!("value2", pair.as_str());
                                                        }
                                                        _ => {
                                                            panic!(
                                                                "Unexpected rule: {:?}",
                                                                pair.as_rule()
                                                            );
                                                        }
                                                    },
                                                    _ => panic!("Unexpected property index: {}", i),
                                                }
                                            }
                                        }
                                    }

                                    _ => {
                                        panic!("Unexpected rule: {:?}", pair.as_rule());
                                    }
                                }
                            }
                        }
                        _ => {
                            panic!("Unexpected section item: {:?}", pair.as_rule());
                        }
                    },
                    _ => {
                        if pair.as_rule() != Rule::EOI {
                            panic!("Unexpected org item at index {}: {:?}", i, pair.as_rule());
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn test_parse_hyperlink() {
        init();

        let content = r"

* Section
TEST1
[[https://example.com]] TEST2
[[https://example.com][Dectription]] TEST3
TEST4
";

        let mut ctx = Context::new();
        let _org = parse(&mut ctx, content).unwrap_or_else(|e| panic!("{}", e));
    }

    #[test]
    fn test_rule_org_simple1() {
        init();

        let content = r":PROPERTIES:
:ID:   value
:END:
#+TITLE: title

";
        let pairs = OrgParser::parse(Rule::org, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            for _pair in pair.into_inner() {
                // debug!("{:?}", pair);
            }
        }
    }

    #[test]
    fn test_parse_org() {
        init();

        let content = r":PROPERTIES:
:ID:   value
:END:
#+TITLE: title
#+STARTUP: overview

* SECTION 1
SCHEDULED: <2035-12-03 Wed 12:34>
DEADLINE: <2035-12-03 Wed 10:30>
#+KEYWORD1: title1
:PROPERTIES:
:ID: 461e7f4a-5467-4e1b-baed-517a02c00b9c
:CREATED: <2024-01-02 Tue 12:34>
:END:
:LOGBOOK:
CLOCK: [2024-02-27 Tue 09:56]--[2024-02-27 Tue 17:56] =>  8:00
:END:
#+KEYWORD2: title2
CONTENT1
CONTENT2

* SECTION 2

";

        let mut ctx = Context::new();
        let org = parse(&mut ctx, content).unwrap_or_else(|e| panic!("{}", e));

        // debug!("{:?}", org);

        assert_eq!(1, org.properties.len());
        assert_eq!(2, org.keywords.len());
        assert_eq!(2, org.sections.len());

        let sec = org.sections.first().unwrap();
        assert_eq!(1, sec.drawers.len());

        let rems = org.get_reminders();
        assert_eq!(6, rems.len());
    }

    #[test]
    fn test_parse_file() -> Result<()> {
        init();
        let mut d = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        d.push("tests/resources/test-1.org");

        let content = std::fs::read_to_string(&d)?;
        let mut ctx = Context::new();

        let org = parse(&mut ctx, &content)?;

        let _sec = &org.sections[1];
        // debug!("{:?}", org);
        // debug!("{:?}", &sec.contents);
        let links = org.get_hyperlinks();
        debug!("{:?}", links);

        let result = serde_json::to_string(&org)?;
        debug!("{:?}", result);

        Ok(())
    }

    #[test]
    fn test_parse_sections_after_blank_line() {
        init();
        let content = "* A\nline1\n\nline2\n* B\nline3\n";
        let mut ctx = Context::new();
        let org = parse(&mut ctx, content).unwrap_or_else(|e| panic!("{}", e));

        assert_eq!(2, org.sections.len());
        assert_eq!("A", org.sections[0].title.trim());
        assert_eq!("B", org.sections[1].title.trim());
    }

    #[test]
    fn test_rebuild_hierarchy_from_headline_level() {
        init();
        let content = "* Root\n** Child 1\n*** Grandchild\n** Child 2\n* Root 2\n";
        let mut ctx = Context::new();
        let org = parse(&mut ctx, content).unwrap_or_else(|e| panic!("{}", e));

        assert_eq!(2, org.sections.len());
        assert_eq!("Root", org.sections[0].title.trim());
        assert_eq!("Root 2", org.sections[1].title.trim());

        let root = &org.sections[0];
        assert_eq!(2, root.sections.len());
        assert_eq!("Child 1", root.sections[0].title.trim());
        assert_eq!("Child 2", root.sections[1].title.trim());
        assert_eq!(1, root.sections[0].sections.len());
        assert_eq!("Grandchild", root.sections[0].sections[0].title.trim());
    }

    fn count_sections_recursive(sections: &[Section]) -> usize {
        sections
            .iter()
            .map(|section| 1 + count_sections_recursive(&section.sections))
            .sum()
    }

    #[test]
    fn test_parse_complex_structure_section_counts() -> Result<()> {
        init();
        let mut d = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        d.push("tests/resources/complex_structure.org");

        let content = std::fs::read_to_string(&d)?;
        let mut ctx = Context::new();
        let org = parse(&mut ctx, &content)?;

        assert_eq!(5, org.sections.len());
        assert_eq!(16, count_sections_recursive(&org.sections));
        assert_eq!("プロジェクト管理", org.sections[0].title.trim());
        assert_eq!("個人タスク", org.sections[1].title.trim());
        assert_eq!(2, org.sections[0].sections.len());
        assert_eq!(2, org.sections[1].sections.len());

        Ok(())
    }

    // === New feature tests ===

    #[test]
    fn test_rule_priority() {
        init();
        let content = "[#A]";
        let pairs = OrgParser::parse(Rule::priority, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            for inner in pair.into_inner() {
                assert_eq!(Rule::priority_value, inner.as_rule());
                assert_eq!("A", inner.as_str());
            }
        }
        // Test priority B and C
        for (input, expected) in [("[#B]", "B"), ("[#C]", "C")] {
            let pairs = OrgParser::parse(Rule::priority, input).unwrap_or_else(|e| panic!("{}", e));
            for pair in pairs {
                for inner in pair.into_inner() {
                    assert_eq!(expected, inner.as_str());
                }
            }
        }
    }

    #[test]
    fn test_rule_src_block() {
        init();
        let content = "#+BEGIN_SRC python\nprint(\"hello\")\n#+END_SRC\n";
        let pairs = OrgParser::parse(Rule::src_block, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            let mut lang = String::new();
            let mut body = String::new();
            for inner in pair.into_inner() {
                match inner.as_rule() {
                    Rule::src_block_lang => lang = inner.as_str().trim().to_string(),
                    Rule::src_block_body => body = inner.as_str().to_string(),
                    _ => {}
                }
            }
            assert_eq!("python", lang);
            assert_eq!("print(\"hello\")", body);
        }
    }

    #[test]
    fn test_rule_src_block_empty_body() {
        init();
        let content = "#+BEGIN_SRC rust\n\n#+END_SRC\n";
        let pairs = OrgParser::parse(Rule::src_block, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            let mut lang = String::new();
            let mut body = String::new();
            for inner in pair.into_inner() {
                match inner.as_rule() {
                    Rule::src_block_lang => lang = inner.as_str().trim().to_string(),
                    Rule::src_block_body => body = inner.as_str().to_string(),
                    _ => {}
                }
            }
            assert_eq!("rust", lang);
            assert!(body.is_empty(), "Expected empty body, got: {:?}", body);
        }
    }

    #[test]
    fn test_headline_with_priority_and_tags() {
        init();
        let content = "** TODO [#A] Fix the bug :work:urgent:";
        let pairs = OrgParser::parse(Rule::headline, content).unwrap_or_else(|e| panic!("{}", e));
        for pair in pairs {
            let mut symbol = String::new();
            let mut todo = String::new();
            let mut priority = String::new();
            let mut title = String::new();
            let mut tags = Vec::new();
            for inner in pair.into_inner() {
                match inner.as_rule() {
                    Rule::headline_symbol => symbol = inner.as_str().to_string(),
                    Rule::todo_status => todo = inner.as_str().to_string(),
                    Rule::priority => {
                        priority = inner
                            .into_inner()
                            .next()
                            .map(|p| p.as_str().to_string())
                            .unwrap_or_default();
                    }
                    Rule::headline_title => title = inner.as_str().trim().to_string(),
                    Rule::tags => {
                        for t in inner.into_inner() {
                            tags.push(t.as_str().to_string());
                        }
                    }
                    _ => {}
                }
            }
            assert_eq!("**", symbol);
            assert_eq!("TODO", todo);
            assert_eq!("A", priority);
            assert_eq!("Fix the bug", title);
            assert_eq!(vec!["work", "urgent"], tags);
        }
    }

    #[test]
    fn test_parse_section_with_code_block() {
        init();
        let content = "* Example section\n#+BEGIN_SRC python\ndef hello():\n    print('world')\n#+END_SRC\n\n";
        let mut ctx = Context::new();
        let org = parse(&mut ctx, content).unwrap();
        assert_eq!(1, org.sections.len());
        let sec = &org.sections[0];
        assert_eq!("Example section", sec.title);
        assert_eq!(1, sec.code_blocks.len());
        assert_eq!("python", sec.code_blocks[0].language);
        assert!(sec.code_blocks[0].body.contains("def hello()"));
    }

    #[test]
    fn test_parse_section_with_priority_and_tags() {
        init();
        let content = "* TODO [#B] Important task :project:review:\nSome content here\n\n";
        let mut ctx = Context::new();
        let org = parse(&mut ctx, content).unwrap();
        assert_eq!(1, org.sections.len());
        let sec = &org.sections[0];
        assert_eq!(Some("TODO".to_string()), sec.todo_status);
        assert_eq!(Some("B".to_string()), sec.priority);
        assert_eq!("Important task", sec.title.trim());
        assert_eq!(vec!["project", "review"], sec.tags);
    }

    #[test]
    fn test_custom_todo_keywords() {
        init();
        for keyword in [
            "NEXT",
            "WAITING",
            "CANCELLED",
            "CANCELED",
            "HOLD",
            "SOMEDAY",
        ] {
            let content = format!("* {} Some task\n\n", keyword);
            let mut ctx = Context::new();
            let org = parse(&mut ctx, &content).unwrap();
            assert_eq!(1, org.sections.len());
            assert_eq!(
                Some(keyword.to_string()),
                org.sections[0].todo_status,
                "Failed for keyword: {}",
                keyword
            );
        }
    }

    #[test]
    fn test_display_with_priority_tags_code_blocks() {
        init();
        let content =
            "* TODO [#A] My task :work:home:\n#+BEGIN_SRC python\nprint('test')\n#+END_SRC\n\n";
        let mut ctx = Context::new();
        let org = parse(&mut ctx, content).unwrap();
        let sec = &org.sections[0];
        let displayed = sec.display().to_string();
        assert!(displayed.contains("TODO"), "Missing TODO in display");
        assert!(displayed.contains("[#A]"), "Missing priority in display");
        assert!(displayed.contains("My task"), "Missing title in display");
        assert!(displayed.contains(":work:home:"), "Missing tags in display");
        assert!(
            displayed.contains("#+BEGIN_SRC python"),
            "Missing src block begin"
        );
        assert!(
            displayed.contains("print('test')"),
            "Missing src block body"
        );
        assert!(displayed.contains("#+END_SRC"), "Missing src block end");
    }

    #[test]
    fn test_section_without_todo_is_title() {
        init();
        let content = "* Regular heading\n\n";
        let mut ctx = Context::new();
        let org = parse(&mut ctx, content).unwrap();
        assert_eq!(1, org.sections.len());
        let sec = &org.sections[0];
        assert!(sec.todo_status.is_none());
        assert_eq!("Regular heading", sec.title);
    }

    #[test]
    fn test_plain_list_unordered() {
        init();
        let content = "* Section\n- Item 1\n+ Item 2\n\n";
        let mut ctx = Context::new();
        let org = parse(&mut ctx, content).unwrap();
        let sec = &org.sections[0];
        assert_eq!(1, sec.lists.len());
        let list = &sec.lists[0];
        assert_eq!(2, list.items.len());
        assert_eq!("-", list.items[0].bullet);
        assert_eq!("Item 1", list.items[0].text);
        assert_eq!("+", list.items[1].bullet);
        assert_eq!("Item 2", list.items[1].text);
    }

    #[test]
    fn test_plain_list_ordered() {
        init();
        let content = "* Section\n1. First\n2) Second\n\n";
        let mut ctx = Context::new();
        let org = parse(&mut ctx, content).unwrap();
        let sec = &org.sections[0];
        assert_eq!(1, sec.lists.len());
        let list = &sec.lists[0];
        assert_eq!(2, list.items.len());
        assert_eq!("1.", list.items[0].bullet);
        assert_eq!("First", list.items[0].text);
        assert_eq!("2)", list.items[1].bullet);
        assert_eq!("Second", list.items[1].text);
    }

    #[test]
    fn test_plain_list_checkbox() {
        init();
        let content = "* Section\n- [ ] Unchecked\n- [X] Checked\n- [-] Partial\n\n";
        let mut ctx = Context::new();
        let org = parse(&mut ctx, content).unwrap();
        let list = &org.sections[0].lists[0];
        assert_eq!(Some(CheckboxState::Unchecked), list.items[0].checkbox);
        assert_eq!(Some(CheckboxState::Checked), list.items[1].checkbox);
        assert_eq!(Some(CheckboxState::Partial), list.items[2].checkbox);
    }

    #[test]
    fn test_plain_list_description() {
        init();
        let content = "* Section\n- Term :: Description\n\n";
        let mut ctx = Context::new();
        let org = parse(&mut ctx, content).unwrap();
        let item = &org.sections[0].lists[0].items[0];
        assert_eq!(ListKind::Description, item.kind);
        assert_eq!(Some("Term".to_string()), item.description_term);
        assert_eq!("Description", item.text);
    }

    #[test]
    fn test_plain_list_nested() {
        init();
        let content = "* Section\n- L1\n  - L2\n    - L3\n\n";
        let mut ctx = Context::new();
        let org = parse(&mut ctx, content).unwrap();
        let list = &org.sections[0].lists[0];
        assert_eq!(3, list.items.len());
        assert_eq!(0, list.items[0].indent);
        assert_eq!(2, list.items[1].indent);
        assert_eq!(4, list.items[2].indent);
    }

    #[test]
    fn test_plain_list_display() {
        init();
        let content = "* Section\n- Item 1\n- [X] Done\n- Term :: Info\n\n";
        let mut ctx = Context::new();
        let org = parse(&mut ctx, content).unwrap();
        let displayed = org.display().to_string();
        assert!(displayed.contains("- Item 1"));
        assert!(displayed.contains("- [X] Done"));
        assert!(displayed.contains("- Term :: Info"));
    }

    #[test]
    fn test_table_parsing() {
        init();
        let content = "
* Table Test
| Name | Age | Group |
|------+-----+-------|
| Bob  | 20  | A     |
| Alice| 25  | B     |
";
        let mut ctx = Context::new();
        let org = parse(&mut ctx, content).unwrap();

        println!("{:#?}", org.sections[0].tables);
        assert_eq!(1, org.sections.len());

        // テーブルが1つあることを確認
        assert_eq!(1, org.sections[0].tables.len());
        let table = &org.sections[0].tables[0];

        // 4行あることを確認（ヘッダー1行、区切り1行、データ2行）
        assert_eq!(4, table.rows.len());

        // 1行目
        if let TableRow::Standard(cells) = &table.rows[0] {
            assert_eq!(3, cells.len());
            assert_eq!("Name", cells[0]);
            assert_eq!("Age", cells[1]);
            assert_eq!("Group", cells[2]);
        } else {
            panic!("Expected Standard row");
        }

        // 2行目
        assert_eq!(TableRow::Rule, table.rows[1]);

        // 3行目
        if let TableRow::Standard(cells) = &table.rows[2] {
            assert_eq!(3, cells.len());
            assert_eq!("Bob", cells[0]);
            assert_eq!("20", cells[1]);
            assert_eq!("A", cells[2]);
        } else {
            panic!("Expected Standard row");
        }
    }

    #[test]
    fn test_table_parsing_edge_cases() {
        init();
        let content = "
* Edge Case
| A | B |   |
|   |   |   |
";
        let mut ctx = Context::new();
        let org = parse(&mut ctx, content).unwrap();
        let table = &org.sections[0].tables[0];
        assert_eq!(2, table.rows.len());

        if let TableRow::Standard(cells) = &table.rows[0] {
            assert_eq!(3, cells.len(), "Expected 3 cells in first row");
            assert_eq!("A", cells[0]);
            assert_eq!("B", cells[1]);
            assert_eq!("", cells[2]);
        } else {
            panic!("Expected Standard row");
        }

        if let TableRow::Standard(cells) = &table.rows[1] {
            assert_eq!(3, cells.len(), "Expected 3 cells in second row (all empty)");
            assert_eq!("", cells[0]);
            assert_eq!("", cells[1]);
            assert_eq!("", cells[2]);
        } else {
            panic!("Expected Standard row");
        }
    }
}
