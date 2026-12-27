// What this is, and what everybody who uses it may do with it. The GNU General Public License wants that in sight.
import { me } from "../../session";
import { Card } from "./parts";

export function AboutPage() {
  const { version = "", source = "" } = me.value?.about ?? {};
  return (
    <Card title={`whitepaper ${version}`}>
      <p>
        Copyright © the authors of whitepaper. This is free software: you may use, study, change and pass it on under
        the terms of the <b>GNU General Public License, version 3</b>.
      </p>
      <p>It comes without any warranty, to the extent permitted by law.</p>
      <div class="row">
        <a class="button" href="/licence.txt" target="_blank" rel="noopener">
          Licence
        </a>
        <a class="button" href="/notices.txt" target="_blank" rel="noopener">
          Works of others in it
        </a>
        {source && (
          <a class="button" href={source} target="_blank" rel="noopener noreferrer">
            Source code
          </a>
        )}
      </div>
    </Card>
  );
}
