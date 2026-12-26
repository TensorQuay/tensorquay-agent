"use client";

import "./catalogue";
import { Check, Circle, Eye, EyeOff } from "lucide-react";
import { useId, useRef, useState } from "react";

import { useT } from "../i18n/I18nProvider";
import { Button } from "../ui/Button";
import { Icon } from "../ui/Icon";
import { Input } from "../ui/Input";

/** Shows the public password rules as the administrator types; the gateway still enforces its policy. */
export function PasswordField({
  value,
  onChange,
  email,
  setup,
  disabled,
  error,
  label,
  name = "password",
  readOnly,
  checklist = setup,
  replaceFilled = false,
}: {
  value: string;
  onChange: (value: string) => void;
  email: string;
  setup: boolean;
  disabled: boolean;
  /** The form's own words for an empty or short password (WEB-U-355); the browser's bubble is off (`noValidate`). */
  error?: string | undefined;
  /** The field's own label where "Password" isn't enough, such as a reset's New password. */
  label?: string;
  name?: string;
  /** Read-only, not disabled, while a change is on its way: the field keeps the keyboard's focus (WEB-U-273). */
  readOnly?: boolean;
  /** The rule checklist under the field; a new password's confirmation has the hints without it. */
  checklist?: boolean;
  /**
   * The first focus selects what the browser filled in, so what the person types replaces it (WEB-U-789): typed into the
   * middle of a saved password it made a mix of both, and the sign-in was refused. Never what they typed themselves.
   */
  replaceFilled?: boolean;
}) {
  const own = useRef({ reached: !replaceFilled, pressed: false, hold: false });
  const [visible, setVisible] = useState(false);
  const rulesId = useId();
  const t = useT();
  const rules = [
    { label: t("password.length"), met: Array.from(value).length >= 12 },
    {
      label: t("password.notEmail"),
      met:
        value.length > 0 &&
        (!email.trim() ||
          !value.toLowerCase().includes(email.trim().toLowerCase())),
    },
  ];
  return (
    <div className="password-field stack">
      <div className="password-input">
        <Input
          label={label ?? t("password.label")}
          name={name}
          type={visible ? "text" : "password"}
          autoComplete={setup ? "new-password" : "current-password"}
          value={value}
          onChange={(event) => {
            // The browser fills the field in without the focus; with it, this is the person typing.
            if (event.target === document.activeElement)
              own.current.reached = true;
            onChange(event.target.value);
          }}
          onMouseDown={() => {
            own.current.pressed = true;
            own.current.hold = false;
          }}
          onFocus={(event) => {
            const { reached, pressed } = own.current;
            own.current.reached = true;
            if (reached || !event.target.value) return;
            event.target.select();
            own.current.hold = pressed;
          }}
          onMouseUp={(event) => {
            // The release of that same click would put the cursor back into the text.
            if (own.current.hold) event.preventDefault();
            own.current.pressed = false;
            own.current.hold = false;
          }}
          required
          minLength={setup ? 12 : 1}
          maxLength={1024}
          disabled={disabled}
          readOnly={readOnly}
          aria-describedby={checklist ? rulesId : undefined}
          {...(error ? { error } : {})}
          adornment={
            <Button
              variant="ghost"
              className="password-toggle icon-button"
              aria-label={t(visible ? "password.hide" : "password.show")}
              title={t(visible ? "password.hide" : "password.show")}
              onClick={() => setVisible(!visible)}
              disabled={disabled}
            >
              <Icon glyph={visible ? EyeOff : Eye} />
            </Button>
          }
        />
      </div>
      {checklist && (
        <ul className="password-rules type-small muted" id={rulesId}>
          {rules.map(({ label, met }) => (
            <li
              key={label}
              aria-label={t("password.ruleState", {
                rule: label,
                met: met ? "yes" : "no",
              })}
              data-met={met}
            >
              <Icon glyph={met ? Check : Circle} size={16} />
              {label}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
