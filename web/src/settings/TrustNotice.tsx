// A proxy Bosh doesn't trust, asked about by the checks of its address
// (DESIGN.md#checking-through-a-proxy-bosh-doesnt-trust): whether it's this
// person's, what trusting it means, and how to, for whoever can. Any device
// nearby can send the headers that raise the question, so Trust is never the
// page's main button; one on the internet is added in Reverse proxies, which
// asks again; and Docker's gateway, which other connections come from too,
// isn't trusted with one press.
import type { ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link } from "react-router";
import { t as translate } from "../i18n";
import type { components } from "../schema";
import { Button, cx, Notice } from "../ui";
import { guideUrl, type SuggestedProxy } from "./address/data";
import { TEXT_LINK } from "./common";
import { mono } from "./setBy";

type Proxies = components["schemas"]["TrustedProxies"];

/** The config file's key and name, and the environment variable and flag: the same in every language. */
const KEY = "trusted_proxies";
const FILE = "bosh.toml";
export const VARIABLE = "BOSH_TRUSTED_PROXIES";
const FLAG = "--trusted-proxies";

/** What names each place the list can be set, for the lines that point there. */
export const SOURCE = {
  file: { file: mono(FILE), key: mono(KEY) },
  environment: { key: mono(VARIABLE) },
  flag: { key: mono(FLAG) },
};

/** Where to add a proxy to trust, when the list is set outside Settings. */
export function AddWhereSet({ setBy }: { setBy: NonNullable<Proxies["set_by"]> }) {
  const { t } = useTranslation("settings");
  return {
    file: <Trans t={t} i18nKey="network.proxies.addToFile" components={SOURCE.file} />,
    environment: <Trans t={t} i18nKey="network.proxies.addToEnvironment" components={SOURCE.environment} />,
    flag: <Trans t={t} i18nKey="network.proxies.addToFlag" components={SOURCE.flag} />,
  }[setBy];
}

/** Where an address is, inside a sentence: "on this network". */
export const placeIn = (place: components["schemas"]["ProxyPlace"]) =>
  translate(`settings:network.proxies.placeIn.${place}`);

/** The guide's part on telling a proxy of one's own, Docker's gateway among them. */
const HOW_TO_TELL = guideUrl("managing-your-server/away-from-home/#trust-the-proxy");

/** How to tell a proxy of one's own: for Docker's gateway, in the Trust button's place. */
function Unsure() {
  const { t } = useTranslation("settings");
  return (
    <p>
      <Trans
        t={t}
        i18nKey="network.proxies.ask.unsure"
        components={{
          guide: (
            <a href={HOW_TO_TELL} target="_blank" rel="noopener noreferrer" className={cx("tap-line", TEXT_LINK)} />
          ),
        }}
      />
      <span className="sr-only"> {t("address.newTab")}</span>
    </p>
  );
}

/** What to know before trusting `proxy`: whose it must be, and what Bosh then believes. */
export function AboutTrusting({ proxy }: { proxy: SuggestedProxy }) {
  const { t } = useTranslation("settings");
  const internet = proxy.place === "internet";
  return (
    <>
      <p>
        {t(internet ? "network.proxies.ask.onlyInternet" : "network.proxies.ask.only")}{" "}
        {t("network.proxies.ask.believes")}
      </p>
      {/* One on the internet is never Docker's gateway. */}
      {!internet && <Unsure />}
    </>
  );
}

export function TrustNotice(props: {
  proxy: SuggestedProxy;
  /** The list, for who changes it and where. */
  proxies: Proxies;
  /** What goes wrong until it's trusted, for the check asking. */
  why: string;
  busy: boolean;
  onTrust: () => void;
}) {
  const { t } = useTranslation("settings");
  const { proxy, proxies } = props;
  const { address } = proxy;
  // Another administrator can't answer for the owner, so isn't asked whose it is.
  if (!proxies.set_by && !proxies.changes)
    return (
      <Notice
        tone="question"
        icon="proxy"
        live={false}
        title={
          <Trans
            t={t}
            i18nKey={proxies.owner ? "network.proxies.ask.ownerTitle" : "network.proxies.ask.ownerTitleNoName"}
            values={{ address, owner: proxies.owner }}
            components={{ mono: mono(address) }}
          />
        }
      >
        <p>{props.why}</p>
      </Notice>
    );
  let how: ReactNode = null;
  if (proxies.set_by) how = <AddWhereSet setBy={proxies.set_by} />;
  else if (proxy.place === "internet" || proxy.gateway)
    how = (
      <Trans
        t={t}
        i18nKey={proxy.gateway ? "network.proxies.ask.addThere" : "network.proxies.ask.addThereInternet"}
        components={{ proxies: <Link to="/settings/network#reverse-proxies" className={cx("tap-line", TEXT_LINK)} /> }}
      />
    );
  return (
    <Notice
      tone="question"
      icon="proxy"
      live={false}
      title={
        <Trans t={t} i18nKey="network.proxies.ask.title" values={{ address }} components={{ mono: mono(address) }} />
      }
      action={
        !how && (
          <Button kind="secondary" busy={props.busy && t("network.proxies.adding")} onClick={props.onTrust}>
            {t("network.proxies.trust", { address })}
          </Button>
        )
      }
    >
      <p>{props.why}</p>
      <AboutTrusting proxy={proxy} />
      {how && <p>{how}</p>}
    </Notice>
  );
}
