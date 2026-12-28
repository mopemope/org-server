# Org Server

A Rust-based server for parsing Org-mode files and managing reminders with JSON export capabilities.

## Features

### Core Functionality
- **Org-mode File Parser**: Comprehensive parsing of Org-mode syntax using Pest grammar
- **Reminder System**: Desktop notifications for scheduled tasks and deadlines
- **File Monitoring**: Automatic detection of changes in Org-mode files
- **Web Server**: HTTP API for interacting with and modifying Org files (Read & Write)
- **MCP Server**: Exposes Org-mode operations to LLMs via Model Context Protocol

### JSON Export (New!)
- **Command-line JSON Export**: Convert Org-mode files to structured JSON format
- **Pretty-print Support**: Human-readable formatted JSON output
- **Flexible Configuration**: Control output format, depth limits, and included information
- **File and Console Output**: Export to files or display in terminal

## Installation

```bash
# Clone the repository
git clone https://github.com/mopemope/org-server.git
cd org-server

# Build the project
cargo build --release

# The binary will be available at target/release/org-server
```

## Usage

### JSON Export Mode

Convert Org-mode files to JSON format:

```bash
# Basic JSON export to console
org-server parse example.org

# Pretty-printed JSON export to file
org-server parse example.org --output output.json --pretty

# Include position information and control depth
org-server parse example.org --include-position --max-depth 5 --pretty

# Include empty sections in output
org-server parse example.org --include-empty-sections --pretty
```

#### JSON Export Options

- `--output <FILE>`: Output file path (default: stdout)
- `--pretty`: Format JSON with indentation for readability
- `--include-position`: Include position information in JSON output
- `--include-empty-sections`: Include sections with no content
- `--max-depth <N>`: Maximum depth for nested sections (default: 10)

### Server Mode

Run as a background service for file monitoring and reminders:

```bash
# Start server with default configuration
org-server server

# Start server with custom configuration
org-server server --config /path/to/config.toml --port 3000 --host 127.0.0.1
```

If the default config file does not exist, `org-server` creates a template automatically.

#### Server Options

- `--config <FILE>`: Configuration file path
- `--port <PORT>`: Override `server_port` in config
- `--host <HOST>`: Override `server_host` in config

### MCP (Model Context Protocol)

The server exposes MCP tools via Streamable HTTP at `http://<mcp_host>:<mcp_port>/mcp/sse`.

Available MCP tools:

- **`search_org_files`**: Search managed Org files for a query string
- **`get_org_file_content`**: Get the raw content of an Org file
- **`list_todos`**: List TODO items, optionally filtered by keyword
- **`get_agenda`**: Get upcoming SCHEDULED and DEADLINE items
- **`search_by_tag`**: Find headlines by tag
- **`insert_content`**: Insert new content into an Org file
- **`update_headline`**: Update an existing headline's title and body
- **`delete_headline`**: Delete a headline and its entire subtree
- **`update_todo_status`**: Change the TODO state of a task
- **`update_scheduling`**: Add or update SCHEDULED/DEADLINE timestamps
- **`append_task`**: Append a new top-level task to an Org file

Search results count LF, CRLF and CR as line endings, starting at line 1. A file under overlapping `org_path` directories is searched once. Files with invalid UTF-8 are skipped, even if the first matching line precedes the encoding error.

When the watcher can no longer read or parse a file, it clears that file’s cached tasks and pending reminders. A successful refresh after a write or rescan restores them.

### HTTP API

The server provides RESTful HTTP APIs for direct interaction.

**Read API**:
- `GET /api/orgs/{filepath}`: Retrieve the parsed JSON AST of an Org file

**Write API**:
- `POST /api/edit/headline/insert/{filepath}`: Insert text after a specific headline
- `POST /api/edit/headline/update/{filepath}`: Update a headline
- `POST /api/edit/headline/delete/{filepath}`: Delete a headline and its subtree
- `POST /api/edit/todo/{filepath}`: Update the TODO status of a task
- `POST /api/edit/schedule/{filepath}`: Update SCHEDULED or DEADLINE timestamps
- `POST /api/edit/append/{filepath}`: Append a new top-level task

Each HTTP or MCP edit that selects a headline takes one `target` object. Use a persistent Org property ID (`{"id":"task-17"}`), a unique sequence of heading names (`{"path":["Projects","Release"]}`), or a one-based line number. With a line number, supply the expected title to detect edits that have moved the heading.

```sh
curl -X POST http://127.0.0.1:3000/api/edit/todo/tasks.org \
  -H 'Content-Type: application/json' \
  -d '{"target":{"line_number":12,"expected_title":"Release"},"new_status":"DONE"}'
```

HTTP and MCP body edits preserve the single planning line immediately below the heading and the attached `:PROPERTIES:` drawer. Insertion starts below them. Updating a headline replaces its own body and keeps child headings. To set a deadline, send `{"target":{"id":"task-17"},"scheduling_type":"DEADLINE","timestamp":"<2030-02-01 Fri>"}` to `POST /api/edit/schedule/tasks.org`. A second planning keyword shares the existing line so the ID stays attached. Subsequent lines are body text for editing purposes. For compatibility the reader still recognizes simple timestamps on separate lines. Keep both keywords on one line when editing. Agenda entries and reminders use the first date of a range. Duplicate occurrences of the requested keyword return `409 AMBIGUOUS_TARGET`. Malformed planning lines, invalid dates or times, and line breaks in a replacement title or TODO status return `400 INVALID_TARGET`.

Headline fields must fit on one line and parse back into the requested title, status, priority and tags. Pass status and tags separately when appending a task, for example `{"title":"Release","status":"TODO","tags":["work","team"]}`. Supported status keywords are `TODO`, `DOING`, `DONE`, `NEXT`, `WAITING`, `CANCELLED`, `CANCELED`, `HOLD` and `SOMEDAY` (case-insensitive). Use an empty status to clear it. Edits that would silently change another field return HTTP `400 INVALID_TARGET` or MCP invalid parameters without writing the file.

If a relative file path identifies different files under multiple `org_path` roots, HTTP returns `409 AMBIGUOUS_FILE`. Use a unique relative path, such as `projects%2Ftasks.org` in an HTTP URL, or give the files distinct names. A repeated ID or heading path returns `409 AMBIGUOUS_TARGET`. Use a unique ID or the current line and title to select the intended heading. A stale line or mismatched title returns `400 INVALID_TARGET`. MCP reports these selection errors as invalid parameters.

## Supported Org-mode Elements

The parser supports a comprehensive set of Org-mode syntax:

### Document Structure
- **Headlines**: `*`, `**`, `***` etc. with titles
- **Sections**: Hierarchical document organization
- **Keywords**: `#+TITLE:`, `#+AUTHOR:`, `#+DATE:`, etc.

### Content Elements
- **Text Content**: Plain text with formatting
- **Hyperlinks**: Body and preamble text support `[[target]]` and `[[target][description]]`. JSON stores the target and optional description without the surrounding delimiters.
- **Lists**: Bullet points and checkboxes
- **Properties**: `:PROPERTIES:` blocks with key-value pairs
- **Drawers**: `:LOGBOOK:` and custom drawers retain timestamps, blank lines and text within each row. For indented drawers, the optional JSON field `indent` contains the opening marker’s spaces and tabs. Both markers use this indentation when rendered. A standalone `:END:` closes the drawer. An unclosed drawer stops at the next heading or drawer marker, so editing the preceding heading keeps the following entry intact.
- **Tables and lists**: The final row or list item is parsed even when the file has no trailing newline. Only separator lines made of dashes, plus signs, pipes and spacing starting with `|-` are represented as table rules. Other rows retain their cell text.
- **Source blocks**: A second unescaped `#+BEGIN_SRC` before `#+END_SRC` starts a separate block. Prefix literal block delimiters in examples with a comma.

### Scheduling
- **SCHEDULED**: `SCHEDULED: <2024-01-15 Mon 09:00>`
- **DEADLINE**: `DEADLINE: <2024-01-20 Sat>`
- **Time Stamps**: Active and inactive timestamps

### Advanced Features
- **Unicode Support**: Full support for international characters
- **Deep Nesting**: Configurable depth limits for complex documents
- **Error Handling**: Robust parsing with detailed error messages

## JSON Output Format

The JSON export creates a structured representation of your Org-mode files:

```json
{
  "filename": null,
  "id": null,
  "title": "Document Title",
  "keywords": [
    {"key": "TITLE", "value": "Document Title"},
    {"key": "AUTHOR", "value": "Author Name"}
  ],
  "sections": [
    {
      "id": "section-id",
      "headline_symbol": "*",
      "title": "Section Title",
      "properties": [...],
      "contents": [...],
      "scheduling": [...],
      "sections": [...]
    }
  ]
}
```

## Configuration

Create a configuration file for server mode:

```toml
# org-server.toml
org_path = ["~/org"]
server_port = 3000
mcp_host = "127.0.0.1"  # optional, default: 127.0.0.1
mcp_port = 3001          # optional, default: 3001
# When connecting through a proxy or a wildcard bind, list the host clients send.
# mcp_allowed_hosts = ["org.example.com"]
# Browser clients must send a trusted Origin. Native clients can omit Origin.
# mcp_allowed_origins = ["https://org.example.com:443"]
```

## Development

### Project Structure

```
org-server/
├── parser/          # Org-mode parsing library
│   ├── src/
│   │   ├── parser.rs      # Core parsing logic
│   │   ├── json_conversion.rs  # JSON export functionality
│   │   └── reminder.rs    # Reminder extraction
│   └── org.pest     # Pest grammar definition
└── server/          # Main application
    ├── src/
    │   ├── main.rs         # Application entry point
    │   ├── cli.rs          # Command-line interface
    │   ├── json_output.rs  # JSON export implementation
    │   └── ...
    └── Cargo.toml
```

### Running Tests

```bash
# Run all tests
cargo test

# Run specific test module
cargo test json_output

# Run with output
cargo test -- --nocapture
```

### Building

```bash
# Development build
cargo build

# Release build (optimized)
cargo build --release

# Check without building
cargo check
```

## Examples

### Example Org-mode File

```org
#+TITLE: Project Management
#+AUTHOR: John Doe
#+DATE: 2024-01-01

* Tasks
:PROPERTIES:
:ID: tasks-section
:CATEGORY: work
:END:

This section contains project tasks.

** Important Task
SCHEDULED: <2024-01-15 Mon 09:00> DEADLINE: <2024-01-20 Sat>

This is a critical task that needs attention.

*** Subtask
- [ ] Review requirements
- [X] Initial research completed

** Another Task
:LOGBOOK:
CLOCK: [2024-01-10 Wed 10:00]--[2024-01-10 Wed 12:00] =>  2:00
:END:

Task with time tracking information.

* Notes
:PROPERTIES:
:ID: notes-section
:END:

** Learning Resources
Check out the [[https://orgmode.org/][Org-mode website]] for more information.

- Emacs integration
- Mobile apps
- Export formats
```

### Corresponding JSON Output

The above Org-mode file would be converted to a structured JSON format containing all the hierarchical information, properties, scheduling data, and content.

## Contributing

1. Fork the repository
2. Create a feature branch
3. Make your changes
4. Add tests for new functionality
5. Submit a pull request

## License

This project is licensed under MIT/Apache-2.0.

## Changelog

### v0.1.0 (Current)
- ✅ Core Org-mode parsing functionality
- ✅ Reminder system with desktop notifications
- ✅ File monitoring and change detection
- ✅ Basic web server
- ✅ **NEW**: Command-line JSON export functionality
- ✅ **NEW**: Pretty-print JSON formatting
- ✅ **NEW**: Configurable output options
- ✅ **NEW**: Unicode and international character support
