// The home page: what the product is, then the way into each part of the documentation.
import React from "react";
import Layout from "@theme/Layout";
import Link from "@docusaurus/Link";

type Part = { title: string; text: string; links: [string, string][] };

const PARTS: Part[] = [
  {
    title: "Get started",
    text: "Install on one Linux host or a Mac with Docker, create the first administrator and run a task.",
    links: [
      ["Install", "/deploy"],
      ["First administrator and task", "/deploy#first-administrator-route-and-task"],
    ],
  },
  {
    title: "Using it",
    text: "Tasks, files and workspaces, the desktop, sharing, channels, helpers and keys.",
    links: [
      ["Tasks", "/docs/user-guide/tasks"],
      ["Workspaces", "/docs/user-guide/workspaces"],
      ["Channels", "/docs/user-guide/channels"],
    ],
  },
  {
    title: "Administering",
    text: "People, models, internet access, limits, connectors, environments and upgrades.",
    links: [
      ["Settings pages", "/docs/admin-guide/web-settings"],
      ["Extensions", "/docs/admin-guide/extensions"],
      ["Upgrading", "/deploy#upgrading-to-a-new-release"],
    ],
  },
  {
    title: "Developers",
    text: "Start tasks and read their events from your own scripts and systems, with an API token.",
    links: [
      ["Your first API call", "/docs/developers/first-api-call"],
      ["API reference", "/api"],
      ["Protocol reference", "/docs/protocol-reference"],
    ],
  },
  {
    title: "Releases",
    text: "What each release changed, and what an upgrade needs.",
    links: [
      ["Changelog", "/CHANGELOG"],
      ["Upgrade notes", "/docs/admin-guide#upgrading"],
    ],
  },
  {
    title: "Help",
    text: "When something does not work as expected.",
    links: [
      ["Troubleshooting", "/docs/help/troubleshooting"],
      ["Questions", "/docs/help/faq"],
    ],
  },
];

export default function Home(): React.JSX.Element {
  return (
    <Layout
      title="Documentation"
      description="TensorQuay Agent: a self-hosted AI agent server. Install it, use it, run it, and build on its API."
    >
      <main className="tqa-home">
        <header className="tqa-home__hero container">
          <h1 className="tqa-home__title">TensorQuay Agent</h1>
          <p className="tqa-home__lead">
            A self-hosted AI agent server: every task gets its own sandboxed computer, with local or cloud models. For
            a team sharing one machine, or one person with their own files and hardware.
          </p>
          <div className="tqa-home__actions">
            <Link className="button button--primary button--lg" to="/deploy">
              Install
            </Link>
            <Link className="button button--secondary button--lg" to="/docs/user-guide">
              Read the user guide
            </Link>
            <Link className="button button--secondary button--lg" to="/api">
              API reference
            </Link>
          </div>
        </header>
        <section className="tqa-home__parts container" aria-label="The documentation">
          {PARTS.map((part) => (
            <div key={part.title} className="tqa-home__part">
              <h2>{part.title}</h2>
              <p>{part.text}</p>
              <ul>
                {part.links.map(([label, to]) => (
                  <li key={to}>
                    <Link to={to}>{label}</Link>
                  </li>
                ))}
              </ul>
            </div>
          ))}
        </section>
      </main>
    </Layout>
  );
}
