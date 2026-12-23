// Sample inputs and form labels. Execution and formatting live in src/tools-live/console.ultra.
export const demos = {
  ultragrep: {
    title: "Find matching lines",
    fields: [
      {"label": "Search pattern", "value": "fault"},
      {"label": "events.log", "value": "09:31  ready\n09:32  Fault in sensor 7\n09:33  retrying\n09:34  fault cleared\n09:35  online\n", "multiline": true},
    ],
  },
  ultrawc: {
    title: "Count lines, words and bytes",
    fields: [
      {"label": "notes.txt", "value": "The doors are open.\nThe lights are on.\nTwo seats remain.\n", "multiline": true},
    ],
  },
  ultrashasum: {
    title: "Change a byte to change the checksum",
    fields: [
      {"label": "message.txt", "value": "Hello, UltraLang!", "multiline": true},
    ],
  },
  ultragzip: {
    title: "Compress a message and read it back",
    fields: [
      {"label": "Message", "value": "sensor 03 · 22°C · stable\nsensor 03 · 22°C · stable\nsensor 03 · 22°C · stable\nsensor 03 · 22°C · stable\nsensor 03 · 22°C · stable\nsensor 03 · 22°C · stable\n", "multiline": true},
    ],
    download: ["message.txt.gz", "application/gzip"],
  },
  ultratar: {
    title: "Pack two files and list the archive",
    fields: [
      {"label": "readme.txt", "value": "Two tickets for the evening show.", "multiline": true},
      {"label": "seats.csv", "value": "seat,name\n01,Ada\n02,Jo\n", "multiline": true},
    ],
    download: ["tickets.tar", "application/x-tar"],
  },
  ultrajq: {
    title: "Select values from a JSON document",
    fields: [
      {"label": "Filter", "value": ".tickets[] | .name"},
      {"label": "JSON", "value": "{\n  \"tickets\": [\n    {\"name\": \"Ada\", \"seat\": 1},\n    {\"name\": \"Jo\", \"seat\": 2}\n  ]\n}", "multiline": true},
    ],
  },
  ultraawk: {
    title: "Choose which columns to print",
    fields: [
      {"label": "AWK program", "value": "{print $2}"},
      {"label": "Rows", "value": "01  Ada    paid\n02  Jo     paid\n03  Grace  waiting\n", "multiline": true},
    ],
  },
  ultrafind: {
    title: "Search a sample file tree",
    fields: [
      {"label": "Name pattern", "value": "*.ultra"},
      {"label": "Paths in the project", "value": "src/main.ultra\nsrc/ui.ultra\ntests/ui.ultra\nREADME.md\nnotes.txt", "multiline": true},
    ],
  },
  ultrased: {
    title: "Apply a substitution to every row",
    fields: [
      {"label": "Sed expression", "value": "s/standby/online/g"},
      {"label": "Input", "value": "north   standby\nsouth   offline\neast    standby\nwest    online\n", "multiline": true},
    ],
  },
  ultrasort: {
    title: "Sort numbers",
    fields: [
      {"label": "Order", "options": [["-g", "Smallest first"], ["-gr", "Largest first"]], "value": "-g"},
      {"label": "One number per line", "value": "180\n3\n42\n21\n7\n", "multiline": true},
    ],
  },
  ultradiff: {
    title: "Compare two versions",
    fields: [
      {"label": "before.txt", "value": "capacity = 2\nsold = 2\n", "multiline": true},
      {"label": "after.txt", "value": "capacity = 3\nsold = 2\nwaiting = 0\n", "multiline": true},
    ],
  },
  ultracsv: {
    title: "Turn a CSV table into JSON Lines",
    fields: [
      {"label": "CSV with column names", "value": "name,seat,status\nAda,01,paid\nJo,02,paid\nGrace,03,waiting\n", "multiline": true},
    ],
  },
  ultradb: {
    title: "Write keys and reopen the database",
    fields: [
      {"label": "Batch commands (PUT, GET, DEL, COUNT)", "value": "PUT name Ada\nGET name\nPUT city London\nPUT name Grace\nDEL city", "multiline": true},
    ],
  },
  ultrasql: {
    title: "Total orders by customer",
    fields: [
      {"label": "SQL for an in-memory database", "value": "CREATE TABLE orders (name TEXT, qty INT);\nINSERT INTO orders VALUES\n  ('Ada',2), ('Grace',1), ('Ada',3);\nSELECT name, SUM(qty) FROM orders\nGROUP BY name ORDER BY name;", "multiline": true},
    ],
  },
  ultragit: {
    title: "Compare edits with the staged file",
    fields: [
      {"label": "Working copy of tickets.txt", "value": "Tickets\nSold: 2\nCapacity: 4\nWaiting: 0\n", "multiline": true},
    ],
  },
  ultramake: {
    title: "Preview the build order",
    fields: [
      {"label": "Makefile (start recipes with a tab)", "value": "release: app\n\ttar -czf release.tgz app\napp: main.ultra\n\tultra build main.ultra -o app", "multiline": true},
      {"label": "Dry-run target (release or app)", "value": "release", "multiline": false},
    ],
  },
}
