import { Fragment } from "preact";
import { HELP, shown } from "../keys";
import { prefs } from "../prefs";
import { Link, Modal } from "../ui";

export default function KeyHelp({ onClose }: { onClose: () => void }) {
  return (
    <Modal title="Keyboard shortcuts" onClose={onClose}>
      {HELP.map(([where, keys]) => (
        <Fragment key={where}>
          <h3>{where}</h3>
          <dl class="keys">
            {keys.map(([k, what]) => (
              <Fragment key={k}>
                <dt>
                  {shown(k).map((x, i) => (
                    <kbd key={i}>{x}</kbd>
                  ))}
                </dt>
                <dd>{what}</dd>
              </Fragment>
            ))}
          </dl>
        </Fragment>
      ))}
      <p class="muted">
        {prefs().keys ? "Single letters can be switched off under" : "Single letters are switched off under"}{" "}
        <Link href="/settings/appearance" onFollow={onClose}>
          Settings → Appearance
        </Link>
        .
      </p>
      <div class="row">
        <button class="primary" onClick={onClose}>
          Close
        </button>
      </div>
    </Modal>
  );
}
