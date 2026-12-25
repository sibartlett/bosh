// Edit details (specs/web.md#a-works-page, DESIGN.md#saving-in-a-dialog):
// a work's fields as a draft, each with where its value came from, and an
// age rating with the country it's for.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { providerName } from "./aboutWork";
import { api, call, Failure, type WorkDetail } from "./api";
import { andList, date } from "./format";
import { t } from "./i18n";
import { knownCountry } from "./names";
import type { components } from "./schema";
import {
  announce,
  Button,
  controlClass,
  Dialog,
  DialogCancel,
  DialogFoot,
  DialogSave,
  Icon,
  Problem,
  Spinner,
} from "./ui";
import { refreshWatchState } from "./watchState";
import { fieldLabel, fieldSaid, sourceName, valueOf, valueText } from "./workFields";

type WorkFields = components["schemas"]["WorkFields"];
type FieldInfo = components["schemas"]["FieldInfo"];
type ReplacedInfo = components["schemas"]["ReplacedInfo"];

/** What Save does to a field: nothing, back to the value it replaced, or a value of the owner's. */
type FieldChange = null | { revert: true } | { set: unknown };

/** What `text` in the field asks for, against what's saved. */
function changeOf(info: FieldInfo, text: string): FieldChange {
  const shown = valueText(info.value);
  const value = valueOf(info.field, text);
  if (valueText(value) === shown) return null;
  // Back to the value the edit replaced: Use TMDB's, or typed out again.
  if (info.source === "owner" && info.replaced && valueText(value) === valueText(info.replaced.value))
    return { revert: true };
  return { set: value };
}

/**
 * Edit details: a draft of the work's fields, written all at once on
 * Save (DESIGN.md#saving-in-a-dialog). A field changed becomes the owner's
 * and stays through refreshes; the value an edit replaced is kept, and its
 * Use TMDB's puts it back in the form, to go back on Save.
 */
export function EditDialog({ work, onClose }: { work: WorkDetail; onClose: () => void }) {
  const { t } = useTranslation("work");
  const client = useQueryClient();
  const key = ["fields", work.id];
  const fields = useQuery({
    queryKey: key,
    queryFn: () => call(api.GET("/api/v1/works/{id}/fields", { params: { path: { id: work.id } } })),
    staleTime: 0,
  });
  // What's typed in each field, where it differs from what's saved.
  const [draft, setDraft] = useState<Record<string, string>>({});
  const [errors, setErrors] = useState<Record<string, string>>({});
  const form = useRef<HTMLFormElement>(null);
  const loaded = fields.data;
  const textOf = (info: FieldInfo) => draft[info.field] ?? valueText(info.value);
  const changes = (loaded?.fields ?? [])
    .map((info) => [info, changeOf(info, textOf(info))] as const)
    .filter((pair): pair is readonly [FieldInfo, NonNullable<FieldChange>] => pair[1] !== null);
  const provider = loaded?.provider;
  const save = useMutation({
    // What's sent is fixed when Save is pressed; the fields are read-only while it saves.
    mutationFn: (sent: typeof changes) => {
      const set: Record<string, unknown> = {};
      const revert: string[] = [];
      for (const [info, change] of sent) {
        if ("revert" in change) revert.push(info.field);
        else set[info.field] = change.set;
      }
      // Every field in one request, written all or none.
      return call(
        api.PATCH("/api/v1/works/{id}/fields", {
          params: { path: { id: work.id } },
          body: { set, revert } as components["schemas"]["FieldsChange"],
        }),
      );
    },
    onSuccess: (answer: WorkFields, sent) => {
      client.setQueryData(key, answer);
      // Its page, and every card that shows it, with its new title.
      void refreshWatchState(client, work.id);
      const title = valueText(answer.fields.find((f) => f.field === "title")?.value) || work.title;
      const named = andList(sent.map(([info]) => fieldSaid(info.field, work.kind)));
      onClose();
      announce(t("edit.savedFields", { title, fields: named }));
    },
    onError: (error) => {
      if (error instanceof Failure && Object.keys(error.fields).length > 0) setErrors(error.fields);
    },
  });
  const press = () => {
    if (changes.length === 0 || save.isPending || !loaded) return;
    // Checked first: a work keeps a title.
    const title = loaded.fields.find((f) => f.field === "title");
    if (title && !textOf(title).trim()) {
      const from = title.replaced?.source === "provider" ? providerName(provider) : null;
      setErrors({ title: from ? t("edit.needsTitleFrom", { provider: from }) : t("edit.needsTitle") });
      requestAnimationFrame(() => form.current?.querySelector<HTMLElement>("[aria-invalid=true]")?.focus());
      return;
    }
    save.reset();
    save.mutate(changes);
  };
  const type = (field: string, text: string) => {
    setDraft((now) => ({ ...now, [field]: text }));
    setErrors(({ [field]: _, ...rest }) => rest);
  };
  const keepMine = (info: FieldInfo) => {
    setDraft(({ [info.field]: _, ...rest }) => rest);
    setErrors(({ [info.field]: _, ...rest }) => rest);
  };
  const otherProblem = save.error && !(save.error instanceof Failure && Object.keys(save.error.fields).length > 0);
  return (
    <Dialog
      open
      onClose={onClose}
      title={t("edit.title")}
      className="adm-dialog wide"
      description={t("edit.description")}
      closeButton
      editor={{
        dirty: changes.length > 0,
        saving: save.isPending,
        discard: t("edit.discard", { title: work.title }),
      }}
    >
      {fields.error && !loaded ? (
        <Problem error={fields.error} retry={() => void fields.refetch()} />
      ) : !loaded ? (
        <Spinner />
      ) : (
        <form
          ref={form}
          className="meta-form"
          noValidate
          onSubmit={(event) => event.preventDefault()}
          onKeyDown={(event) => {
            // Enter in a one-line field is Save, unless it's a TV's OK that starts or ends a date (`defaultPrevented`).
            const taken = event.defaultPrevented || event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229;
            if (event.key !== "Enter" || !(event.target instanceof HTMLInputElement) || taken) return;
            event.preventDefault();
            press();
          }}
        >
          {loaded.fields.map((info) => (
            <FieldRow
              // A value the server answered with starts the field afresh.
              key={`${info.field}:${JSON.stringify(info.value)}:${info.source}`}
              info={info}
              label={fieldLabel(info.field, work.kind)}
              provider={provider}
              text={textOf(info)}
              change={changeOf(info, textOf(info))}
              error={errors[info.field]}
              saving={save.isPending}
              onType={(text) => type(info.field, text)}
              onUseReplaced={() => info.replaced && type(info.field, valueText(info.replaced.value))}
              onKeepMine={() => keepMine(info)}
            />
          ))}
        </form>
      )}
      {otherProblem && <Problem error={save.error} />}
      <DialogFoot sticky>
        <DialogCancel>{t("cancel")}</DialogCancel>
        <DialogSave type="button" busy={save.isPending && t("saving")} onClick={press}>
          {t("save")}
        </DialogSave>
      </DialogFoot>
    </Dialog>
  );
}

/** The value of a field that isn't an edit, by where it came from: "From TMDB, for the United States". */
function fromLine(info: FieldInfo, provider?: string | null): string {
  if (!valueText(info.value)) return t("work:edit.notSet");
  return t("work:edit.from", { source: ratingOf(sourceName(info.source, provider), info.country) });
}

/** Where a value is from, with the country a rating is for: "TMDB, for the United States". */
function ratingOf(source: string, code: string | null | undefined): string {
  const country = knownCountry(code);
  return country ? t("work:edit.sourceFor", { source, country }) : source;
}

/** The owner's edit, and the value it replaced, whose country is said where it's another. */
function editLine(info: FieldInfo, provider?: string | null): string {
  const { replaced } = info;
  const country = knownCountry(info.country);
  const day = replaced?.on ? date(replaced.on, { dateStyle: "medium" }) : null;
  const edited = country
    ? day
      ? t("work:edit.yourEditOnFor", { day, country })
      : t("work:edit.yourEditFor", { country })
    : day
      ? t("work:edit.yourEditOn", { day })
      : t("work:edit.yourEdit");
  if (!replaced) return edited;
  const from = ratingOf(sourceName(replaced.source, provider), otherCountry(info, replaced));
  return `${edited} ${t("work:edit.replaced", { from, value: replacedValue(replaced) })}`;
}

/** The value an edit goes back to on Save. */
function goesBackLine(info: FieldInfo, replaced: ReplacedInfo, provider?: string | null): string {
  const value = replacedValue(replaced);
  const other = otherCountry(info, replaced);
  if (replaced.source !== "provider")
    return t("work:edit.goesBack", { from: ratingOf(sourceName(replaced.source, provider), other), value });
  const country = knownCountry(other);
  const said = { provider: providerName(provider), value };
  return country ? t("work:edit.goesBackProviderFor", { ...said, country }) : t("work:edit.goesBackProvider", said);
}

const replacedValue = (replaced: ReplacedInfo) => valueText(replaced.value) || t("work:edit.nothing");

/** The country a replaced rating was for, where it isn't the edit's own. */
const otherCountry = (info: FieldInfo, replaced: ReplacedInfo) =>
  replaced.country === info.country || !valueText(replaced.value) ? null : replaced.country;

function FieldRow(props: {
  info: FieldInfo;
  label: string;
  provider?: string | null;
  text: string;
  change: FieldChange;
  error?: string;
  saving: boolean;
  onType: (text: string) => void;
  onUseReplaced: () => void;
  onKeepMine: () => void;
}) {
  const { info, provider } = props;
  const { t } = useTranslation("work");
  const id = useId();
  const replaced = info.replaced;
  const goingBack = props.change !== null && "revert" in props.change;
  // Focus follows what it pressed, which goes: to Keep mine, else the field.
  const focusAfter = (selector: string) =>
    requestAnimationFrame(() =>
      (document.querySelector<HTMLElement>(`[id="${id}-source"] ${selector}`) ?? document.getElementById(id))?.focus(),
    );
  const control = {
    id,
    value: props.text,
    "aria-describedby": `${props.error ? `${id}-error ` : ""}${id}-source`,
    "aria-invalid": props.error ? (true as const) : undefined,
    className: controlClass,
    readOnly: props.saving,
    onChange: (event: { target: { value: string } }) => props.onType(event.target.value),
  };
  const useWord =
    replaced?.source === "provider" ? t("edit.useProvider", { provider: providerName(provider) }) : t("edit.goBack");
  return (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={id} className="text-sm font-semibold text-ink-soft">
        {props.label}
      </label>
      {info.field === "summary" ? (
        <textarea {...control} rows={5} dir="auto" />
      ) : (
        <input {...control} type={info.field === "date" ? "date" : "text"} dir="auto" />
      )}
      {props.error && (
        <span id={`${id}-error`} className="flex items-start gap-1.5 text-sm text-danger">
          <Icon name="alert" className="mt-px size-4" />
          {props.error}
        </span>
      )}
      <p id={`${id}-source`} className={info.source === "owner" && !goingBack ? "source is-override" : "source"}>
        {info.source === "owner" && goingBack && replaced ? (
          <>
            <span>{goesBackLine(info, replaced, provider)}</span>
            <Button
              kind="quiet"
              disabled={props.saving}
              onClick={() => {
                props.onKeepMine();
                focusAfter("[data-use-replaced]");
              }}
              data-keep-mine
            >
              {t("edit.keepMine")}
            </Button>
          </>
        ) : info.source === "owner" ? (
          <>
            {/* Together, so a line that wraps keeps its pencil. */}
            <span className="flex min-w-0 items-start gap-2">
              <Icon name="pencil" />
              {editLine(info, provider)}
            </span>
            {replaced && (
              <Button
                kind="quiet"
                disabled={props.saving}
                data-use-replaced
                onClick={() => {
                  props.onUseReplaced();
                  focusAfter("[data-keep-mine]");
                }}
              >
                {useWord}
              </Button>
            )}
          </>
        ) : (
          <span>{fromLine(info, provider)}</span>
        )}
      </p>
    </div>
  );
}
