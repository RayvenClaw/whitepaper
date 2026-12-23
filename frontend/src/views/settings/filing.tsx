// What happens with documents: labels for new ones, the inbox, deadlines, letters, share links.
import { useState } from "preact/hooks";
import { AboutFields, LookFields } from "../../about";
import { byName, nameIn, prefs, type Template } from "../../prefs";
import { customFields } from "../../session";
import { SHARE_DAYS, SHARE_FILES } from "../../sharing";
import { Link, Modal } from "../../ui";
import { Card, Entry, Pick, Row, Switch, set } from "./parts";

export function NewPage() {
  return (
    <Card
      title="New documents get"
      resets={["upload"]}
      hint="For uploads, scans, memos and letters from this web interface. You can change it each time."
    >
      <AboutFields about={prefs().upload} withDate={false} onChange={(upload) => set({ upload })} />
    </Card>
  );
}

export function InboxPage() {
  const p = prefs();
  const dates = customFields.value.filter((f) => f.data_type === "date");
  return (
    <>
      <Card title="Inbox" resets={["saveReviews"]}>
        <Switch
          label="Saving a document takes it out of the inbox"
          hint="Whoever saved it has looked at it."
          on={p.saveReviews}
          onChange={(saveReviews) => set({ saveReviews })}
        />
      </Card>
      <Card title="Deadlines" resets={["deadlineField"]} hint="The dashboard lists what has to be done next.">
        <Pick
          label="Custom field that says until when"
          value={p.deadlineField ?? 0}
          options={[[0, "None"], ...dates.map((f): [number, string] => [f.id, f.name])]}
          onChange={(id) => set({ deadlineField: id || null })}
        />
        {!dates.length && (
          <p class="muted">
            Create a <Link href="/manage/fields">custom field</Link> of the type date first, e.g. “Due”.
          </p>
        )}
      </Card>
    </>
  );
}

type Kind = "memoTemplates" | "letterTemplates";

export function WritingPage() {
  const p = prefs();
  const [edit, setEdit] = useState<{ kind: Kind; at: number; t: Template }>();
  const [address, setAddress] = useState<{ old: string; now: string }>();
  const list = (kind: Kind, title: string) => (
    <Card title={title} resets={[kind]} hint="{date} becomes the day on which the template is used.">
      <ul class="lines">
        {p[kind].map((t, at) => (
          <li key={t.name}>
            <span>{t.name}</span>
            <button type="button" onClick={() => setEdit({ kind, at, t })}>
              Edit
            </button>
            <button
              type="button"
              class="danger"
              onClick={() =>
                confirm(`Delete the template “${t.name}”?`) && set({ [kind]: p[kind].filter((_, i) => i !== at) })
              }
            >
              Delete
            </button>
          </li>
        ))}
        {!p[kind].length && <li class="muted">None.</li>}
      </ul>
      <button type="button" onClick={() => setEdit({ kind, at: p[kind].length, t: { name: "", title: "", text: "" } })}>
        New template
      </button>
    </Card>
  );
  const keep = (e: Event) => {
    e.preventDefault();
    if (!edit) return;
    const t = { ...edit.t, name: edit.t.name.trim() };
    // one name, one template: they are chosen by it
    const rest = p[edit.kind]
      .map((x, i) => (i === edit.at ? t : x))
      .filter((x, i) => i === edit.at || x.name !== t.name);
    set({ [edit.kind]: edit.at < p[edit.kind].length ? rest : [...rest.filter((x) => x.name !== t.name), t] });
    setEdit(undefined);
  };
  const change = (patch: Partial<Template>) => edit && setEdit({ ...edit, t: { ...edit.t, ...patch } });
  return (
    <>
      <Card title="Font and paper" resets={["look"]}>
        <LookFields look={p.look} onChange={(look) => set({ look })} />
      </Card>
      <Card title="Sender" resets={["sender", "senderContact", "place"]} hint="What a new letter begins with.">
        <Row label="Name and address">
          <Entry rows={3} value={p.sender} onSave={(sender) => set({ sender })} />
        </Row>
        <Row label="Phone, e-mail">
          <Entry rows={2} value={p.senderContact} onSave={(senderContact) => set({ senderContact })} />
        </Row>
        <Row label="Place" hint="Stands before the date.">
          <Entry value={p.place} onSave={(place) => set({ place })} />
        </Row>
      </Card>
      {list("memoTemplates", "Templates for memos")}
      {list("letterTemplates", "Templates for letters")}
      <Card title="Address book">
        <ul class="lines">
          {p.contacts.map((a) => (
            <li key={a}>
              <span>
                {nameIn(a)}
                <small>{a.split("\n").slice(1).join(", ")}</small>
              </span>
              <button type="button" onClick={() => setAddress({ old: a, now: a })}>
                Edit
              </button>
              <button
                type="button"
                class="danger"
                onClick={() => confirm(`Delete ${nameIn(a)}?`) && set({ contacts: p.contacts.filter((x) => x !== a) })}
              >
                Delete
              </button>
            </li>
          ))}
          {!p.contacts.length && <li class="muted">Nobody here yet.</li>}
        </ul>
        <button type="button" onClick={() => setAddress({ old: "", now: "" })}>
          New address
        </button>
      </Card>
      {edit && (
        <Modal
          title={edit.at < p[edit.kind].length ? "Edit template" : "New template"}
          onClose={() => setEdit(undefined)}
        >
          <form onSubmit={keep}>
            <label>
              Name
              <input required value={edit.t.name} onInput={(e) => change({ name: e.currentTarget.value })} />
            </label>
            <label>
              {edit.kind === "letterTemplates" ? "Subject" : "Title"}
              <input value={edit.t.title} onInput={(e) => change({ title: e.currentTarget.value })} />
            </label>
            <label>
              Text
              <textarea rows={10} value={edit.t.text} onInput={(e) => change({ text: e.currentTarget.value })} />
            </label>
            <div class="row">
              <button class="primary">Save</button>
              <button type="button" onClick={() => setEdit(undefined)}>
                Cancel
              </button>
            </div>
          </form>
        </Modal>
      )}
      {address && (
        <Modal title={address.old ? "Edit address" : "New address"} onClose={() => setAddress(undefined)}>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              const now = address.now.trim();
              set({ contacts: byName([...p.contacts.filter((x) => x !== address.old && x !== now), now]) });
              setAddress(undefined);
            }}
          >
            <label>
              Name and address
              <textarea
                rows={5}
                required
                placeholder={"Name\nStreet\nTown"}
                value={address.now}
                onInput={(e) => setAddress({ ...address, now: e.currentTarget.value })}
              />
            </label>
            <div class="row">
              <button class="primary">Save</button>
              <button type="button" onClick={() => setAddress(undefined)}>
                Cancel
              </button>
            </div>
          </form>
        </Modal>
      )}
    </>
  );
}

export function SharingPage() {
  const p = prefs();
  return (
    <Card
      title="New share links"
      resets={["shareDays", "shareVersion"]}
      hint="What is chosen already when you create one. All links there are stand under Manage."
    >
      <Pick label="Valid for" value={p.shareDays} options={SHARE_DAYS} onChange={(shareDays) => set({ shareDays })} />
      <Pick
        label="File"
        value={p.shareVersion}
        options={SHARE_FILES}
        onChange={(shareVersion) => set({ shareVersion })}
      />
      <p class="muted">
        <Link href="/manage/links">Show all share links</Link>
      </p>
    </Card>
  );
}
