// The three occasions in remote.md#setting-it-up. The server remembers
// each one across devices. Signing in can finish before the shell mounts.
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import { api, call, type Me } from "../api";
import { isOwner } from "../users/data";
import { Button, Dialog } from "../ui";

type Occasion = import("../schema").components["schemas"]["Occasion"];
let phone: string | undefined;

export function signedInAtHome(me: Me) {
  if (isOwner(me) && me.server?.home && /iPhone|iPod|Android.*Mobile/i.test(navigator.userAgent)) phone = me.profile.id;
}

export function AddressOffer({ me, occasion }: { me: Me; occasion?: Occasion }) {
  const { t } = useTranslation("common");
  const navigate = useNavigate();
  const [show, setShow] = useState(false);
  const asked = useRef(false);
  useEffect(() => {
    if (asked.current || !isOwner(me)) return;
    if (!occasion) {
      if (phone !== me.profile.id) return;
      phone = undefined;
    }
    asked.current = true;
    void call(api.POST("/api/v1/network/address/offer", { body: occasion ?? "phone" })).then(setShow, () => {});
  }, [me, occasion]);
  const action = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (show) action.current?.focus();
  }, [show]);
  if (!show || !isOwner(me)) return null;
  const close = () => setShow(false);
  const setup = () => {
    close();
    const path = "/settings/network/address";
    // Leaving the invitation result would lose the one-time link.
    if (occasion === "invite") window.open(path, "_blank", "noopener");
    else void navigate(path);
  };
  return (
    <Dialog
      narrow
      open={show}
      onClose={close}
      icon="globe"
      title={t("addressOffer.title")}
      description={t(`addressOffer.${occasion ?? "phone"}`)}
      actions={
        <>
          <Button kind="quiet" onClick={close}>
            {t("addressOffer.later")}
          </Button>
          <Button kind="primary" ref={action} onClick={setup}>
            {t("addressOffer.setup")}
          </Button>
        </>
      }
    />
  );
}
