// Renders the gateway's OpenAPI document as Markdown pages: an overview, one page per group of operations and one
// page of schemas. The document has no tags, so operations are grouped by their path. Every operation is rendered
// once; the build stops when one fits no group or is rendered twice.

const METHODS = ["get", "put", "post", "patch", "delete"];

/** The groups, in the order they are matched: the first group whose test matches takes the operation. */
export const GROUPS = [
  {
    file: "health.md",
    title: "Health",
    intro: "Whether the gateway is up and its database is ready. No sign-in.",
    test: (path) => path === "/healthz" || path === "/readyz",
  },
  {
    file: "runtime.md",
    title: "Sandbox runtime",
    intro:
      "Called by the runtime inside a task's sandbox with its run token, which only the gateway issues: the runtime " +
      "link, model and decision-engine relays, connectors, channels and agent teams seen from a run. Scripts " +
      "and other systems do not call these; they are listed so the reference is complete.",
    test: (path) => /^\/(runtime|relay|mcp)\//.test(path),
  },
  {
    file: "accounts.md",
    title: "Sign-in and accounts",
    intro:
      "The first administrator, sign-in and sign-out, your own account, people, invitations and password reset links.",
    test: (path) => /^\/api\/v1\/(auth|setup|users|invitations|password-resets)(\/|$)/.test(path),
  },
  {
    file: "tokens.md",
    title: "API tokens",
    intro:
      "Personal API tokens. Creating, listing and revoking tokens needs a signed-in browser session; the token then " +
      "acts as you on the routes that accept it.",
    test: (path) => /^\/api\/v1\/tokens(\/|$)/.test(path),
  },
  {
    file: "desktop.md",
    title: "Desktop",
    intro: "A desktop task's screen, its notices and stored screenshots, and signing its browser out.",
    test: (path) => /^\/api\/v1\/conversations\/\{id\}\/(screen|screenshots)(\/|$)/.test(path),
  },
  {
    file: "agent-teams.md",
    title: "Agent teams",
    intro: "A task's helpers: read the team and its messages, answer the lead, stop the team; the install's settings.",
    test: (path) => /^\/api\/v1\/(conversations\/\{id\}\/team|admin\/agent-teams)(\/|$)/.test(path),
  },
  {
    file: "files.md",
    title: "Workspaces and files",
    intro:
      "Workspaces and their shares, a task's files, uploads, memory notes, what a run changed, and a folder served " +
      "as a site.",
    test: (path) =>
      /^\/api\/v1\/workspaces(\/|$)/.test(path) ||
      /^\/api\/v1\/conversations\/\{id\}\/(files|uploads|memory|site)(\/|$)/.test(path) ||
      /^\/api\/v1\/conversations\/\{id\}\/runs\/\{run_id\}\/changes/.test(path),
  },
  {
    file: "tasks.md",
    title: "Tasks",
    intro:
      "Tasks (conversations in the API): create one, send messages, read and stream its events, stop a run, and " +
      "choose its model route and environment.",
    test: (path) => /^\/api\/v1\/(conversations|models|templates)(\/|$)/.test(path),
  },
  {
    file: "channels.md",
    title: "Channels",
    intro: "Channels where people and agents post, propose, vote and take on to-dos: members, messages, files, events.",
    test: (path) => /^\/api\/v1\/channels(\/|$)/.test(path),
  },
  {
    file: "your-settings.md",
    title: "Profiles, keys and connectors",
    intro: "Your agent profiles, your keys for web services and Git hosts, and your connector credentials.",
    test: (path) => /^\/api\/v1\/(profiles|host-keys|connectors)(\/|$)/.test(path),
  },
  {
    file: "admin-models.md",
    title: "Administration: models and engines",
    intro: "Model routes and decision engines. Administrators only.",
    test: (path) => /^\/api\/v1\/admin\/(routes|decision)(\/|$)/.test(path),
  },
  {
    file: "admin-keys.md",
    title: "Administration: shared keys",
    intro: "Shared secrets and shared keys for web services: values, consumers, reminders and reads. Administrators only.",
    test: (path) => /^\/api\/v1\/admin\/(secrets|host-keys)(\/|$)/.test(path),
  },
  {
    file: "admin-network.md",
    title: "Administration: internet access and limits",
    intro: "The network allow-list, its presets and recent refusals, and the overridable limits. Administrators only.",
    test: (path) => /^\/api\/v1\/admin\/(egress|limits)(\/|$)/.test(path),
  },
  {
    file: "admin-environments.md",
    title: "Administration: environments and connectors",
    intro:
      "Environment templates and images, where new workspaces run (Docker containers or microVMs) and the microVMs' " +
      "root filesystems, connectors and the install's tool servers. Administrators only.",
    test: (path) =>
      /^\/api\/v1\/admin\/(templates|environment-images|sandbox-backend|connectors|mcp)(\/|$)/.test(path),
  },
  {
    file: "admin-operations.md",
    title: "Administration: usage and sandboxes",
    intro: "The usage report and the running sandboxes. Administrators only.",
    test: (path) => /^\/api\/v1\/admin\/(usage|sandboxes)(\/|$)/.test(path),
  },
];

/** The order the groups are listed in: what a script needs most first, the sandbox's own routes last. */
const LISTED = [
  "tasks.md",
  "files.md",
  "channels.md",
  "agent-teams.md",
  "desktop.md",
  "tokens.md",
  "accounts.md",
  "your-settings.md",
  "admin-models.md",
  "admin-keys.md",
  "admin-network.md",
  "admin-environments.md",
  "admin-operations.md",
  "health.md",
  "runtime.md",
];

/** Escapes text for Markdown outside code spans: table pipes, angle brackets and line breaks. */
function text(value) {
  return String(value ?? "")
    .split(/(`[^`]*`)/)
    .map((part, index) =>
      index % 2 === 1
        ? part
        : part
            .replace(/\\/g, "\\\\")
            .replace(/</g, "&lt;")
            .replace(/>/g, "&gt;")
            // An address in a description is a pattern (https://host[:port]/...), never a link: show it as code.
            .replace(/\b[a-z][a-z0-9+.-]*:\/\/[^\s,;)]*[^\s,;).:]/gi, (address) => `\`${address}\``),
    )
    .join("")
    .replace(/\|/g, "\\|")
    .replace(/\s*\n\s*/g, " ")
    .trim();
}

function code(value) {
  const body = String(value).replace(/\|/g, "\\|");
  return body.includes("`") ? `\`\` ${body} \`\`` : `\`${body}\``;
}

function schemaAnchor(name) {
  return `schema-${name.toLowerCase().replace(/[^a-z0-9]+/g, "-")}`;
}

/** The link for a $ref: a component schema on the schemas page, a protocol frame on the protocol reference. */
function refLink(ref, fromSchemas) {
  const local = ref.match(/^#\/components\/schemas\/(.+)$/);
  if (local) return `[${local[1]}](${fromSchemas ? "" : "schemas.md"}#${schemaAnchor(local[1])})`;
  const protocol = ref.match(/tqa-protocol-v1\.json#\/definitions\/(.+)$/);
  if (protocol) return `[${protocol[1]}](/docs/protocol-reference)`;
  return code(ref);
}

/** A short type for a table cell. */
export function typeOf(schema, fromSchemas = false) {
  if (!schema || typeof schema !== "object") return "any";
  if (schema.$ref) return refLink(schema.$ref, fromSchemas);
  if ("const" in schema) return code(JSON.stringify(schema.const));
  if (schema.enum) return schema.enum.map((value) => code(JSON.stringify(value))).join(", ");
  for (const key of ["oneOf", "anyOf"]) {
    if (schema[key]) return schema[key].map((part) => typeOf(part, fromSchemas)).join(" or ");
  }
  if (schema.allOf) return schema.allOf.map((part) => typeOf(part, fromSchemas)).join(" and ");
  const types = Array.isArray(schema.type) ? schema.type : schema.type ? [schema.type] : [];
  const named = types.map((type) => {
    if (type === "array") return `array of ${typeOf(schema.items, fromSchemas)}`;
    if (type === "string" && schema.format) return `string (${schema.format})`;
    if (type === "integer" && (schema.minimum !== undefined || schema.maximum !== undefined)) {
      const low = schema.minimum ?? "";
      const high = schema.maximum !== undefined && schema.maximum < 1e15 ? schema.maximum : "";
      return low === "" && high === "" ? "integer" : `integer ${[low, high].join("–")}`.replace(/–$/, " or more");
    }
    return type;
  });
  return named.length ? named.join(" or ") : "object";
}

function fieldsTable(schema, fromSchemas) {
  const properties = schema?.properties;
  if (!properties || !Object.keys(properties).length) return "";
  const required = new Set(schema.required ?? []);
  const rows = Object.entries(properties).map(
    ([name, field]) =>
      `| ${code(name)} | ${typeOf(field, fromSchemas)} | ${required.has(name) ? "yes" : ""} | ${text(field.description)} |`,
  );
  return ["| Field | Type | Required | Description |", "|---|---|---|---|", ...rows].join("\n");
}

function signIn(operation) {
  const schemes = (operation.security ?? []).flatMap((entry) => Object.keys(entry));
  if (!schemes.length) return "No sign-in.";
  if (schemes.includes("runtimeBearer")) return "The run token of a task's sandbox (the runtime only).";
  if (schemes.includes("personalToken")) return "A signed-in session or an API token.";
  return "A signed-in browser session only; an API token is refused with `403 session_required`.";
}

function renderOperation(method, path, operation) {
  const lines = [`## ${text(operation.summary)} {#${operation.operationId}}`, ""];
  lines.push(`\`${method.toUpperCase()} ${path}\``, "");
  if (operation.description) lines.push(text(operation.description), "");
  lines.push(`**Sign-in:** ${signIn(operation)}`, "");
  const parameters = operation.parameters ?? [];
  if (parameters.length) {
    lines.push("**Parameters**", "", "| Name | In | Required | Type | Description |", "|---|---|---|---|---|");
    for (const parameter of parameters) {
      const description = parameter.description ?? parameter.schema?.description;
      lines.push(
        `| ${code(parameter.name)} | ${parameter.in} | ${parameter.required ? "yes" : ""} | ` +
          `${typeOf(parameter.schema)} | ${text(description)} |`,
      );
    }
    lines.push("");
  }
  const body = operation.requestBody;
  if (body) {
    lines.push(`**Request body**${body.required ? "" : " (optional)"}`, "");
    for (const [type, content] of Object.entries(body.content ?? {})) {
      lines.push(`${code(type)}: ${typeOf(content.schema)}`, "");
    }
  }
  const responses = Object.entries(operation.responses ?? {}).sort(([a], [b]) => a.localeCompare(b));
  if (responses.length) {
    lines.push("**Responses**", "", "| Status | Meaning | Body |", "|---|---|---|");
    for (const [status, response] of responses) {
      const bodies = Object.entries(response.content ?? {}).map(
        ([type, content]) => `${typeOf(content.schema)}${type === "application/json" ? "" : ` (${code(type)})`}`,
      );
      lines.push(`| ${status} | ${text(response.description)} | ${bodies.join("; ")} |`);
    }
    lines.push("");
  }
  return lines.join("\n");
}

function frontMatter(title, position, slug) {
  return `---\ntitle: ${JSON.stringify(title)}\nsidebar_position: ${position}\nslug: ${slug}\n---\n\n`;
}

/** Renders the whole reference: a map of file name to Markdown, and the number of operations rendered. */
export function renderApi(spec) {
  const byGroup = new Map(GROUPS.map((group) => [group, []]));
  let operations = 0;
  for (const [path, item] of Object.entries(spec.paths)) {
    for (const method of METHODS) {
      const operation = item[method];
      if (!operation) continue;
      const group = GROUPS.find((candidate) => candidate.test(path));
      if (!group) throw new Error(`no API group for ${method.toUpperCase()} ${path}`);
      byGroup.get(group).push([method, path, operation]);
      operations += 1;
    }
  }
  const ids = new Set();
  for (const [, , operation] of [...byGroup.values()].flat()) {
    if (ids.has(operation.operationId)) throw new Error(`operationId ${operation.operationId} is used twice`);
    ids.add(operation.operationId);
  }

  const pages = new Map();
  const listed = LISTED.map((file) => GROUPS.find((group) => group.file === file)).filter(
    (group) => byGroup.get(group).length,
  );
  if (listed.length !== GROUPS.filter((group) => byGroup.get(group).length).length) {
    throw new Error("a group with operations is missing from LISTED");
  }
  listed.forEach((group, index) => {
    const parts = [frontMatter(group.title, index + 2, `/api/${group.file.replace(/\.md$/, "")}`), `# ${group.title}`, "", group.intro, ""];
    parts.push(
      "| Operation | Method and path |",
      "|---|---|",
      ...byGroup
        .get(group)
        .map(([method, path, op]) => `| [${text(op.summary)}](#${op.operationId}) | ${code(`${method.toUpperCase()} ${path}`)} |`),
      "",
    );
    for (const [method, path, operation] of byGroup.get(group)) parts.push(renderOperation(method, path, operation));
    pages.set(group.file, parts.join("\n"));
  });

  const schemas = spec.components?.schemas ?? {};
  const schemaParts = [
    frontMatter("Schemas", listed.length + 2, "/api/schemas"),
    "# Schemas",
    "",
    "The request and response bodies the operations name. The frames of the event stream are described in the " +
      "[protocol reference](/docs/protocol-reference).",
    "",
  ];
  for (const name of Object.keys(schemas).sort()) {
    const schema = schemas[name];
    schemaParts.push(`## ${name} {#${schemaAnchor(name)}}`, "");
    if (schema.description) schemaParts.push(text(schema.description), "");
    const table = fieldsTable(schema, true);
    schemaParts.push(table || `Type: ${typeOf(schema, true)}`, "");
  }
  pages.set("schemas.md", schemaParts.join("\n"));

  const errorCodes = schemas.Error?.properties?.error?.properties?.code?.description ?? "";
  const overview = [
    frontMatter("API reference", 1, "/api"),
    "# API reference",
    "",
    `Every HTTP operation of the gateway, ${operations} in all, rendered from the OpenAPI ${spec.openapi} document ` +
      "in the repository ([download it](pathname:///api/openapi.json)). The web app uses the same API.",
    "",
    "## Calling it",
    "",
    "- **Address:** the installation's public address, the one people open in the browser, followed by the path, " +
      "for example `https://agent.example.com/api/v1/conversations`.",
    "- **Sign-in:** scripts send a personal API token as `Authorization: Bearer <token>`. A person creates one in " +
      "**Settings › API tokens**; it acts as them, with their role. Each operation says what it accepts.",
    "- **Origin:** a request with an API token needs no `Origin` header. A browser session's writes must come from " +
      "the installation's own origin.",
    "- **Idempotency-Key:** actions that create something, such as a task or a message, require this header. Send a " +
      "new unique value for each action; repeating a request with the same key and body returns the first answer.",
    "- **Errors:** a refusal answers `{\"error\": {\"code\", \"message\", ...}}` with a stable `code`. " + text(errorCodes),
    "- **Events:** a task's events are read as pages, or streamed as server-sent events; the frames are in the " +
      "[protocol reference](/docs/protocol-reference).",
    "",
    "A worked example: [your first API call](/docs/developers/first-api-call).",
    "",
    "## Groups",
    "",
    "| Group | Operations |",
    "|---|---|",
    ...listed.map((group) => `| [${group.title}](${group.file}) | ${byGroup.get(group).length} |`),
    "| [Schemas](schemas.md) | |",
    "",
  ];
  pages.set("index.md", overview.join("\n"));
  return { pages, operations };
}
