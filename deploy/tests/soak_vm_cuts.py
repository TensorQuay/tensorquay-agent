"""SOAK-005's link cuts on microVMs (`vm_link_cut`), and what shows that a long cut is over.

A runtime with nothing to send learns of a dead link only by hearing nothing for a while, and the soak's scripted tasks
send all the time. So a microVM's cut waits until its task is quiet, keeps it quiet, and then cuts; one message is sent
during the cut, as a person would. The cut is over only when the runtime has finished a step after it: the message's own
events, a page's new snapshot and the runtime's "disconnected" line all come without a new link."""
import time

from soak_audit import require

# How long a cut waits for its task to be quiet; past the soak's longest runs (567 s was one run in 583 on 23 Dec 2026,
# nine in ten end within 305 s). A task still busy then is cut all the same, and counted as busy.
IDLE_SECONDS = 480
# A quiet runtime notices a silent link by then; a shorter cut may leave its old connection alive.
SILENCE_SECONDS = 65
SHORTEST_CUT = 30
# Up to here a Docker cut keeps its witnesses of old (soak.link_back); a longer one needs a finished step too.
OLD_WITNESS_SECONDS = 60


def length(randomizer, planned, longest):
    """A cut's seconds, `planned` of them before it: two of three outlast the silence, as only those need a new link; the
    third is shorter, when the old one may live on."""
    return (randomizer.randint(SHORTEST_CUT, SILENCE_SECONDS - 1) if planned % 3 == 2
            else randomizer.randint(SILENCE_SECONDS, longest))


def enough(hours, rehearsal):
    """How many quiet microVMs a run must have cut for longer than the silence: 8 in 24 h, 2 in 8 h, none in a short
    run (SOAK-005, decided on 23 Dec 2026)."""
    return 0 if rehearsal or hours < 8 else hours // 3


def begin(record, now):
    """The fault as it starts: waiting for a quiet task, with nothing cut yet."""
    record.update(cut=None, restored=None, sent_at=None, idle=None, wait_until=now + IDLE_SECONDS,
                  deadline=now + IDLE_SECONDS + record["seconds"])
    return record


def quiets(pending, slot):
    """Whether `slot` gets no scripted message now: its cut waits for it, or hasn't sent its own message yet."""
    return any(fault["kind"] == "vm_link_cut" and fault["target"] == slot and fault["sent_at"] is None
               for fault in pending)


def holds_others(pending, rehearsal):
    """A rehearsal's five minutes can't keep every fault clear of a cut that waits: the next ones come after it."""
    return rehearsal and any(fault["kind"] == "vm_link_cut" and fault["cut"] is not None for fault in pending)


def may_cut(fault, pending, rehearsal):
    """In a rehearsal the cut waits for the stack's own faults to be over too; a full run's plan keeps them apart."""
    return not rehearsal or all(other is fault or other["target"] is not None for other in pending)


def advance(soak, fault, witness_seconds):
    """One look at a microVM's cut: cuts, sends the message or restores when each is due; True once the link is back."""
    slot, now = fault["target"], time.monotonic()
    conversation, audit = soak.conversations[slot], soak.audits[slot]
    if fault["cut"] is None:
        quiet = audit.active is None and audit.started == soak.sent[slot]
        if not may_cut(fault, soak.pending, soak.options.rehearsal) or not (quiet or now >= fault["wait_until"]):
            return False
        soak.mark_fault(fault["kind"], [slot])
        fault.update(idle=quiet, timestamp=time.time(), actual=now - soak.started, cut=soak.stack.cut_link(conversation),
                     resume_at=now + fault["seconds"], deadline=now + fault["seconds"] + witness_seconds)
        soak.log("fault", fault=fault)
        return False
    if fault["sent_at"] is None and now >= fault["resume_at"] - fault["seconds"] + fault["message_after"]:
        soak.submit(slot)
        fault["sent_at"] = time.time()
    if fault["restored"] is None:
        if now < fault["resume_at"]:
            return False
        fault.update(steps=len(audit.step_times), restored=soak.stack.restore_link(conversation), restored_at=time.time())
        # The runtime's credential holds its address: with another one the harness itself would have ended the sandbox.
        require(fault["restored"] == fault["cut"]["networks"], "the network gave the microVM another address ({})".format(
            getattr(soak.stack, "taken", None) or "its old one was free"))
        soak.log("link_restored", fault=fault)
        return False
    if not stepped(fault, audit):
        return False
    soak.stack.sandbox(conversation)  # fails if a new sandbox took the old one's place
    return True


def needs_step(fault):
    return fault["kind"] == "vm_link_cut" or fault["seconds"] > OLD_WITNESS_SECONDS


def stepped(fault, audit):
    """The runtime has finished a step since the link was restored. Counted, not timed: a microVM's clock may lag."""
    return len(audit.step_times) > fault["steps"]


def summary(faults):
    cuts = [fault for fault in faults if fault["kind"] == "vm_link_cut"]
    quiet = [fault["seconds"] for fault in cuts if fault["idle"]]
    return {"cuts": len(cuts), "quiet": len(quiet),
            "quiet_past_the_silence": sum(seconds >= SILENCE_SECONDS for seconds in quiet),
            "longest_quiet_seconds": max(quiet, default=0)}


def check_plan(plan, needed):
    """Said before a long run starts, not after its 24 hours."""
    planned = sum(fault["kind"] == "vm_link_cut" and fault["seconds"] >= SILENCE_SECONDS for fault in plan)
    require(planned >= needed, "the plan has {} long cuts on microVMs, {} needed; pick another seed".format(planned, needed))


def check(faults, needed):
    """A run that cut too few quiet microVMs for longer than the silence hasn't tried what these cuts are for."""
    done = summary(faults)["quiet_past_the_silence"]
    require(done >= needed, "{} quiet microVMs' links were cut for {} s or more, {} needed".format(done, SILENCE_SECONDS,
                                                                                               needed))
