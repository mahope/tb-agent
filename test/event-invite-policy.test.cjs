"use strict";

const { describe, it } = require("node:test");
const assert = require("node:assert/strict");
const { loadCalendarRuntime, plain, assertNoWrites } = require("./helpers/calendar-runtime.cjs");

const identity = { key: "id1", email: "organizer@example.com", fullName: "Organizer" };
const daemonPolicy = { allowedAccounts: ["account1"], allowDirectSend: true, modules: ["experiment.calendar"] };
const other = { id: "mailto:alice@example.com" };
const self = { id: "mailto:organizer@example.com" };
const ids = { eventId: "event-1", calendarId: "calendar-1" };
const recurrenceId = "2026-09-28T10:00:00.000Z";
const _scope = { accounts: [], headers: [] };
const create = { title: "Meeting", startDate: "2026-09-28T10:00:00Z", calendarId: "calendar-1", skipReview: true };
const writes = [
  ["updateEvent", { ...ids, title: "Changed" }],
  ["updateEvent", { ...ids, title: "Changed", recurrenceId }],
  ["updateEvent", { ...ids, attendees: [] }],
  ["deleteEvent", ids],
  ["deleteEvent", { ...ids, recurrenceId }],
  ["updateTask", { taskId: "event-1", calendarId: "calendar-1", title: "Changed" }],
];

function load(options) {
  const runtime = loadCalendarRuntime({ identity, daemonPolicy, ...options });
  const call = (name, args) => runtime.daemonDispatcher(name, { ...args, _scope }, new AbortController().signal);
  return { runtime, call };
}

describe("Daemon account policy for calendar writes with attendees", () => {
  for (const [name, args] of writes) {
    const label = `${name} ${JSON.stringify(args)}`;
    it(`refuses ${label} on a meeting without the matching invite identity`, async () => {
      for (const attendee of [other, self]) {
        for (const _inviteIdentity of [undefined, null, "id2"]) {
          const { runtime, call } = load();
          runtime.seedSeries({ attendees: [attendee] });
          assert.match((await call(name, { ...args, _inviteIdentity })).error, /Account policy/);
          assertNoWrites(runtime);
        }
      }
    });

    it(`permits ${label} on a meeting with the matching invite identity`, async () => {
      const { runtime, call } = load();
      runtime.seedSeries({ attendees: [other] });
      const result = await call(name, { ...args, _inviteIdentity: "id1" });
      assert.equal(result.success, true, result.error);
    });

    if (args.attendees) continue;
    it(`permits ${label} without attendees or an invite identity`, async () => {
      const { runtime, call } = load();
      runtime.seedSeries();
      const result = await call(name, args);
      assert.equal(result.success, true, result.error);
    });
  }

  it("refuses a series change when only a stored exception has attendees", async () => {
    const { runtime, call } = load();
    const { master, occurrences } = runtime.seedSeries();
    occurrences[0].attendees = [other];
    master.recurrenceInfo.getExceptionIds = () => [occurrences[0].recurrenceId];
    master.recurrenceInfo.getExceptionFor = () => occurrences[0];
    assert.match((await call("deleteEvent", ids)).error, /Account policy/);
    assertNoWrites(runtime);
  });

  it("checks new attendees against the calendar's current identity", async () => {
    const attendees = [{ email: "alice@example.com" }];
    for (const [name, args] of [["createEvent", create], ["updateEvent", ids]]) {
      for (const [_inviteIdentity, permitted] of [[undefined, false], ["id2", false], ["id1", true]]) {
        const { runtime, call } = load();
        runtime.seedEvent();
        const result = await call(name, { ...args, attendees, _inviteIdentity });
        if (permitted) {
          assert.equal(result.success, true, result.error);
        } else {
          assert.match(result.error, /Account policy/);
          assertNoWrites(runtime);
        }
      }
    }
    const { call } = load();
    assert.equal((await call("createEvent", create)).success, true);
  });

  it("advertises calendar identities and leaves unknown or ambiguous ones null", () => {
    const account = key => ({ identities: [{ key, email: "Organizer@example.com" }] });
    const organizerOnly = { identity: null, organizerId: "mailto:organizer@example.com" };
    for (const [options, expected] of [
      [{}, "id1"],
      [{ identity: null }, null],
      [{ ...organizerOnly, accounts: [account("id3")] }, "id3"],
      [{ ...organizerOnly, accounts: [account("id3"), account("id4")] }, null],
      [{ unreadableIdentity: true }, null],
    ]) {
      const { runtime } = load(options);
      assert.deepEqual(plain(runtime.getCalendarInventory()),
        { calendars: { "calendar-1": expected }, defaultCalendar: "calendar-1" });
    }
    assert.equal(load({ disabled: true }).runtime.getCalendarInventory().defaultCalendar, null);
  });
});
