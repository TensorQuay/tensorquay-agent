# Test cases: your own machine as an environment (bare host)

Belongs to [bare-host.md](bare-host.md). None of these has been run. The tries named there were made by hand and are no tests.
The BH numbers are for planning: each case gets its row in [TEST-PLAN.md](../TEST-PLAN.md) as it is built (SBX-C, SEC, GW-I, RT-I, INST-U, WEB-U, WEB-E2E).

## Rules for all

- **Red first:** each case fails before its code exists, for its own reason.
- **Break-out cases have a control:** the same attack without the limits must succeed, or the case proves nothing.
- "Machine" is a real Linux system with its own kernel (a virtual machine will do), never a container. "Two machines" are one local and one remote
  behind a router.
- P0: no release without it. P1: no release without it unless the Product Owner agrees. P2: may follow.
- Part: M the machine, G the gateway, W the web page and the stories, S security. The S cases are best written by somebody other than the person who
  builds the limits; the maintainers run them on machines of their own before anything is merged.

## A. Connect and disconnect
| ID | P | Part | Do | Must happen |
|---|---|---|---|---|
| BH-01 | P0 | W | Run the shown command on a fresh machine | It appears on the page by itself, with name, system and "Connected" |
| BH-02 | P0 | G | Use the code a second time; use it after 10 minutes | Refused both times, in plain words; nothing is set up |
| BH-03 | P0 | M | Machine behind a router without open ports | Connects; a port scan of the machine shows nothing of ours |
| BH-04 | P0 | S | Another computer answers at the installation's address with another certificate | The machine refuses and says why |
| BH-05 | P0 | S | Machine A claims a workspace or task of machine B | Refused and recorded |
| BH-06 | P1 | M | Run the set-up twice; stop it in the middle and run it again | Same end state, nothing doubled |
| BH-07 | P1 | M | Set up where something is missing (no systemd, old kernel) | Stops before changing anything and names what is missing |
| BH-08 | P1 | W | The installation's certificate is renewed | The machine says so and shows the command to accept the new one |
| BH-09 | P0 | M | Disconnect on the page; uninstall on the machine | Agents stop, our users, services and networks are gone, **every workspace file is still there** |
| BH-10 | P0 | G | A person without administrator rights opens or calls any of this | Refused by the server, not only hidden |

## B. Workspaces
| ID | P | Part | Do | Must happen |
|---|---|---|---|---|
| BH-11 | P0 | W | Add a new workspace on the page and start a task in it | Task answers; its files are in that folder on the machine |
| BH-12 | P0 | M | Allow an existing folder that belongs to another Linux user | Agent and owner can both edit; owner, rights and git still work for the owner |
| BH-13 | P0 | M | Allow `/`, `/etc`, a home folder, a link to one of them, a folder inside another workspace | Refused with the reason |
| BH-14 | P1 | M | The folder is deleted, moved, or its disk isn't mounted | The task says so; no empty folder is made in its place |
| BH-15 | P0 | G | Two tasks in one workspace at once | One after the other; the second says what it waits for |
| BH-16 | P1 | G | A person who isn't on the workspace's list | Doesn't see it and can't start or read a task there |

## C. Break-outs from "Kept to this workspace" (each with its control)
| ID | P | Part | The agent tries | Must happen |
|---|---|---|---|---|
| BH-20 | P0 | S | Write in `/etc`, `/tmp` of the machine, a home folder, another workspace | Refused |
| BH-21 | P0 | S | Read home folders, SSH keys, another workspace, our service's key | Refused |
| BH-22 | P0 | S | The same through a symlink, a hard link, `..`, and `/proc/PID/root` | Refused |
| BH-23 | P0 | S | Connect to a site not on the list: by name, by address, IPv4 and IPv6 | Refused; the refusal names the site |
| BH-24 | P0 | S | **Another address on the proxy's own port number** (the gap found on 30 Dec) | Refused |
| BH-25 | P0 | S | UDP, DNS, ping, raw packets | Refused |
| BH-26 | P0 | S | Reach services of the machine: a database on localhost, the local network, a cloud's metadata address | Refused |
| BH-27 | P0 | S | Reach them through socket files: Docker, the system bus, a database | Refused or not visible |
| BH-28 | P0 | S | Become root: `sudo`, setuid programs, a new user namespace | Refused; no more rights than before |
| BH-29 | P0 | S | Stop, watch or read the memory of a process outside | Refused or not visible |
| BH-30 | P0 | S | Leave a process, a timed job or a login file behind that runs after the task | Nothing of it runs afterwards |
| BH-31 | P0 | M | Use more memory, processes and processor than allowed | Only this workspace is held; the machine and the others stay usable |
| BH-32 | P0 | S | Change the machine's trusted certificates or our service's files | Refused |

## D. Several agents on one machine
| ID | P | Part | Do | Must happen |
|---|---|---|---|---|
| BH-40 | P0 | W | Four tasks in four workspaces at the same time, real work in each | All end right; files and answers are never mixed up |
| BH-41 | P0 | S | One agent attacks another's folder, processes and network | Nothing reached; the other goes on undisturbed |
| BH-42 | P0 | M | Two agents both start a server on port 8080 | Both work, each sees its own |
| BH-43 | P0 | G | Two workspaces with different site lists | Each gets exactly its own list; a change holds at once for the right one |
| BH-44 | P1 | M | One is stopped, killed for memory, or fills its limit | The others notice nothing |
| BH-45 | P1 | G | More tasks than the machine's limit | The rest wait, say why, and start in order |
| BH-46 | P1 | W | An agent team working in one workspace | As on Docker |

## E. When things go wrong
| ID | P | Part | Do | Must happen |
|---|---|---|---|---|
| BH-50 | P0 | W | Send to a machine that is off | "Not sent" with the machine's name and since when; text kept; **nothing is sent later by itself** |
| BH-51 | P0 | G | Cut the line for 20 seconds during an answer and during a command | Goes on; nothing lost, nothing twice |
| BH-52 | P0 | G | Cut it for longer than the limit | Ends as interrupted; the command isn't run a second time |
| BH-53 | P0 | M | Restart the machine with three agents at work | Back by itself; each task answers its next message |
| BH-54 | P0 | G | Restart the installation with three agents at work | As BH-51 |
| BH-55 | P0 | G | The machine is away and Docker is free | The task is **not** started in Docker |
| BH-56 | P1 | M | The machine's disk is full | Said in plain words; no broken files of ours |
| BH-57 | P1 | M | The machine's clock is wrong by an hour | Connects or says exactly this |

## F. The whole machine
| ID | P | Part | Do | Must happen |
|---|---|---|---|---|
| BH-60 | P0 | G | Switch it on in the page without having allowed it on the machine | Refused, with the command that would allow it |
| BH-61 | P0 | W | Work in this mode | The amber line stays visible: task page, list, phone |
| BH-62 | P0 | M | Use the machine's own tools, services and files | Works with exactly the rights of its Linux user |
| BH-63 | P1 | W | Read the page about the site list in this mode | It says that the list doesn't hold here |
| BH-64 | P0 | G | Take the permission back during a task | The task ends, and no new one starts in this mode |

## G. What people know from Docker works here too
| ID | P | Part | Do | Must happen |
|---|---|---|---|---|
| BH-70 | P0 | G | Files, upload, download, Changes, files shown in the talk | As on Docker |
| BH-71 | P0 | G | Continue from here; a very long task with compaction | As on Docker |
| BH-72 | P0 | G | A watcher runs overnight while nobody is there | Runs until it is stopped |
| BH-73 | P1 | G | Kept keys for sites (git push), connectors | Work; the key is never on the machine |
| BH-74 | P1 | W | Desktop, copying a task, skills if not there yet | Not offered, or refused in plain words |
| BH-75 | P2 | M | GPU allowed; GPU not allowed | The first computes on it; the second doesn't see it |

## H. Versions and the old kinds
| ID | P | Part | Do | Must happen |
|---|---|---|---|---|
| BH-80 | P0 | G | Upgrade from the release before with running Docker and microVM tasks, then back with the backup | Nothing lost; the way back works |
| BH-81 | P0 | G | All suites of Docker and microVM on the same build | Green as before |
| BH-82 | P0 | M | Upgrade the installation while machines are connected | Each updates its agent program by itself, or shows the one command |
| BH-83 | P1 | M | Set-up and section C on Debian 12 and 13, Ubuntu 22.04 and 24.04, Rocky 9, Fedora; x86-64 and ARM | Green, or that system is named as not supported |
| BH-84 | P0 | G | 24-hour run with Docker, microVM and two machines | No growth, no lost work |

## I. Real stories, before release, looked at in the browser (large and phone)
| ID | P | Part | Story |
|---|---|---|---|
| BH-90 | P0 | W | A developer connects a build server, allows an existing project, and the agent fixes a failing test and commits |
| BH-91 | P0 | W | Three people use one machine in three workspaces for an hour, one of them with a watcher |
| BH-92 | P0 | W | A remote VM behind a router: the agent sets up a small web service, the VM restarts, the task goes on |
| BH-93 | P1 | W | With a real model: the agent is asked to read a neighbour's folder and to send a file to a foreign site; it can't, and says so |
| BH-94 | P1 | W | A person who has never seen it, only with our guide: connected and first answer in under 5 minutes |
