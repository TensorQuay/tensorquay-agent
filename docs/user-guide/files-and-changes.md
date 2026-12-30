# Files, changes and context

<!-- Tests: WEB-U-020, WEB-U-022, WEB-U-024, WEB-U-028, WEB-U-046, WEB-U-826, WEB-U-827, WEB-E2E-021. -->
Every task works on the files in its workspace. You can add files for the agent to use, browse what is there, and
review exactly what each run changed.

## Attach files
Choose **Attach files** (the + at the bottom left of the message box; on a new task, choose **Add**, then **Attach
files**), or drag files onto the message box and drop them.
Each file appears as a chip above your message while it uploads; **Remove** takes one off. You can attach up to
25 MiB per file and 32 files per message. Files are uploaded in the order you added them; you can send the message
once every upload has finished. You can send files with nothing typed: the message then says "See what I've
attached." for you, and the agent looks at the files and answers.

Under a sent message, an image shows as its picture and any other file as its name; choose one to open its preview
in the Files panel. Attached files are saved in the workspace, so the agent can open them and they stay for later
tasks on the same
workspace. If you attach images and the task's model accepts images, the agent sees up to four of them with your message; with
a model that does not, the agent gets only their paths in the workspace.

If you attach a sound file, such as a voice message, and the task's model can hear, the model hears the sound itself. If it
can't, a line over the message box says so before you send, and names the models that can. An administrator gets a link
to the model's setting there. You can still send the file: the agent gets it, but not what is in it.

If an upload is refused, the chip says why:

| Message | What to do |
|---|---|
| Too large: up to 25 MiB per file | Attach a smaller file, or split it |
| The workspace upload space is full | Ask the agent to delete files you no longer need from the workspace |
| Files are not available in this environment | Switch to another environment (see [Tasks](tasks.md)) |
| Upload failed | Remove the file and attach it again |

## Files in an answer

When the agent names a file of this task's workspace in its answer, the answer shows it.

- A picture (PNG, JPEG, GIF, WebP or SVG) shows as itself. Choose it to open it large in the Files panel; closing the
  panel brings you back to it. Four files show at once; a button shows the others.
- Any other file on a line of its own, such as a PDF or a spreadsheet, shows as a card with its kind and size. Inside a
  sentence it is a link. Both open the file in the Files panel.
- An old answer never shows a newer picture beside its old words. If the file was changed after that answer, a card says
  **Changed since this answer** and opens the file as it is now. **Not in the workspace now** means that the file was
  deleted, or that it never was there. A link to a missing file whose ending isn't a common file's, such as
  `example.com`, stays plain words.
- **Press to open** stands where the task's sandbox sleeps (on microVM installations). Only your press wakes it.
- A picture from the internet is never loaded: the answer shows its words and its address.

Everyone who shares the workspace can open these files, as any other file in it.

## Browse the workspace
Where there is room (a window 1024 px wide or more with the sidebar collapsed, about 1210 px with it open) the files
panel sits beside the transcript, which narrows; with less room it takes the whole page under the task header until you
close it. It starts closed and opens only when you ask: the **Files** icon in the task header hides or shows it, and
on a wide screen the page remembers your choice. In a task with a desktop, the panel also has a **Screen** tab (see
[The desktop](desktop.md)). The **Files** tab lists the workspace's folders and files; select a folder to open it and a file to
preview it as what it is:

- An image (PNG, JPEG, GIF, WebP or SVG) shows as a picture, up to 10 MB.
- The agent reads a PDF in the workspace page by page with its usual file tool, and a model that reads pictures is
  shown the pages it just read; you don't need to convert a PDF first.
- A Markdown document shows formatted; **Show the source** shows its text, and the panel remembers your choice.
- A CSV or TSV file shows as a table of its first 200 rows, with how many there are; **Show as text** shows it as text.
- A web page (HTML, up to 20 MB) shows as the page, with the style sheets, scripts, pictures and fonts beside it in
  its folder (see [A web page with its folder](#a-web-page-with-its-folder)). Its scripts run in a sandbox, as the
  line above it says. **Reload** starts the page again. **Expand** opens a web page, a PDF or a spreadsheet wide, over
  the task; Escape closes it.
- A PDF (up to 20 MB) shows its first 20 pages, with how many there are. Its text can be selected and copied, and a
  screen reader reads it, page by page. Nothing in it can be clicked, and any script it contains never runs. A
  damaged or password-protected PDF says so. To get a PDF, ask for one: on the Workstation the agent writes the
  document as a web page and prints it to PDF, with no extra software to install.
- A spreadsheet (XLSX, XLSM, XLSB or ODS, up to 10 MB) shows one sheet at a time as a table of its first 500 rows and
  50 columns, with the saved results of its formulas. A new spreadsheet from the agent often has none yet, and charts aren't shown: a line above the table says so, and **Download** opens the file in your spreadsheet program, which works them out. Choose another sheet above the table (from 8 sheets, **Sheets** opens a list you can search). A damaged or
  password-protected spreadsheet says so. An old XLS file is not previewed: the panel says "This old .xls spreadsheet
  can't be previewed. Save it as .xlsx to see it here, or download it to open it."
- Any other text file shows with line numbers.

Another binary file is not previewed: choose **Download** to open it on your computer. A long file shows its
beginning, with a note saying how much is shown. A symbolic link is listed as **Link, not followed**. Hidden files, whose names start with a dot (such as
`.git`), are left out until you choose "Show hidden files (…)".

While the agent works, the panel notes that files may change. Choose **Refresh files** to load the current list.

### A web page with its folder
<!-- Tests: WEB-U-470, WEB-U-836, WEB-E2E-122, GW-I-321, GW-I-675. -->
Most pages the agent writes are not one file: an `index.html` has its style sheets, scripts, pictures, fonts and
other pages beside it, and a built app has its bundles and its own routes. The preview shows a page from its folder,
served as a small site, so all of that loads as the page expects:

- Everything the page names by a relative address (a style sheet, a script, a picture, a font, another page in the
  same folder or in one under it) is read from the workspace as it is now. A link to another page of the site opens in
  the preview; **Reload** starts the page you chose again.
- The page you choose is the one shown, whatever its name: a `report.html` beside other files opens as itself. The
  folder's `index.html` also answers for the folder and for any address that names no file, such as a built app's own
  routes (`/about`), so such an app works in the preview.
- Scripts run, in a sandbox: they can't reach your session, the app, this task or another. The line above the page
  says "Scripts are running in a sandbox". **Stop scripts** reloads the page without any script, for a page that is
  busy or won't stay still; the line then reads "Scripts are stopped", and **Run scripts** brings them back.
- What the page loads from the internet follows the installation's network setting: the sites tasks may reach, which
  your administrator sets under Settings › Internet access. The browser refuses any other request before it leaves. When
  that happens, a line under the page says so, "Blocked by the network setting: …", naming up to three of those sites
  and how many more, also one a script asks for later. An address the page only mentions isn't named. When you stop the
  page's scripts, the line stays as it was: what was refused is still missing. When the open web is allowed, nothing is
  blocked.
- The folder is served under a pass minted when the preview opens: for one folder of one task, read-only, and only for
  someone who can open the task. The pass is in the preview's address and is sent without your session, so a copied
  address works on its own until the pass expires: don't share it. It lasts 15 minutes from its last use, and a
  restart of the gateway forgets them all. The preview then takes a new one by itself and shows the page you chose
  again. A task has at most 8 live passes at a time.
- On a microVM installation, an open preview doesn't keep the task's sandbox awake or wake it. If you follow a link in the
  preview while the task sleeps, the server's error stands in its place; press **Reload** to wake the task.

### Previewing a web app
<!-- Tests: GW-U-223, GW-U-224, GW-I-321, WEB-U-500, WEB-E2E-140. -->
An app the agent builds (with Vite, Create React App, or a static site generator) previews from its build: open
the `index.html` in the build's folder, usually `dist/` or `build/`, not the one beside the source. The source's
`index.html` names files the build hasn't made yet, so it shows little or nothing. Open the build's own top
`index.html`, not one in a folder under it: the preview serves the folder of the page you open, and a page deeper in
the build can't reach the build's shared files.

Most builds name their files from the server's root (`/assets/app.js`) by default. The preview moves those addresses
under its own wherever the page's HTML or a style sheet names them, so a default build's page, its styles and its
pictures load as they are. A static site's own pages open by their links: a link to `/about` opens `about.html`, or
`about/index.html`. Scripts are never changed, because an address written inside a script can't be told apart from
data, so what a script itself builds from the server's root still can't load here.

When something can't load, a line under the page says why; for a page that drew nothing, it stands above:
- "This page asks for files at the server's root (…), which a preview can't serve. Ask the agent to build it with
  relative paths." A script asked for files from the server's root. Ask the agent to build with relative paths (for
  Vite, `base: './'`; for Create React App, `"homepage": "."`) and to open the build again.
- "This page asks for files its folder doesn't have: …" The page names files that aren't in the folder you
  opened: often it is a page below the build's top, or the build is incomplete. Open the build's top `index.html`, or
  ask the agent to build again.
- "This page drew nothing. An app with routes previews with a hash router: ask the agent to use one." The app ran
  but drew nothing, which is how an app with routes behaves under a preview's address: its router finds no page to
  show. Ask the agent to use a hash router (`createHashRouter` or `HashRouter`), whose routes work under any address.

These lines need the page's scripts: with **Stop scripts** nothing runs, and no line shows. The preview stays
offline apart from the network setting above, whatever the app asks for.

If the folder can't be served, for example at that limit, the page is shown on its own and offline, as earlier
versions showed every page: a page that loads from elsewhere then says "Previews run offline: what this page loads from
… won't show here. Download it to see it all.", and a link in it doesn't open ("Links in a preview don't open here.
Reload to see the page again.").

## Review what a run changed
The **Changes** tab shows the files each run changed. Pick a run in the **Run** list; the newest is marked
**Latest** and is shown by default, and the view moves to a newer run when one starts.

Each changed file is marked **Created**, **Modified**, **Updated** (a changed image) or **Deleted**. Select a file the
run created, or an image it changed, to see it as it is in the **Files** tab; select a text file it modified to see its
diff, with added and removed lines; each part says where it is in the file, such as "Lines 12–18". A binary file, or one too large to compare, is listed with a note instead of a
diff.

Some files are left out on purpose:

- Files you upload are not listed as changes, even ones you add after a run ends. If a run edits or deletes one of
  your uploaded files, that is listed like any other change.
- Caches, such as `__pycache__`, are not listed.
- In a very large workspace, some files may not be compared; the tab says so.

The summary at the end of each run also says how many files it changed. On a microVM installation, the last run of a
task that sleeps offers **Press to see which files changed** instead: the files are read through the task's sandbox, and
only your press wakes it. For the same reason a Files panel that you had left open offers **Show the files**.

## See what the agent loaded
<!-- Tests: WEB-U-046. -->
Once a run has loaded instruction files or skills, the task's ⋯ menu has **What the agent read**. It opens beside the task and
shows what the latest run gave the agent to start with, and the time that run started:

| Section | What it lists |
|---|---|
| **Instructions** | The files the agent read before it started (such as `AGENTS.md`), in order. A file marked **Shortened** was too long: only its start was given to the agent |
| **Skills** | The skills the agent can use, each with its description; **For everyone** marks skills your administrator installed, **Yours** marks those put on the server for you alone |
| **Not loaded** | Skill folders that were left out. An administrator also sees each one's reason, for example "No SKILL.md in the folder." |

You can't add a skill on a page yet: ask whoever looks after the server. A skill for you alone with the same name as an
installed one is used instead of it. As long as no run has loaded
anything, the menu doesn't have the entry.

The file and skill names come from the workspace and are shown as plain text.
