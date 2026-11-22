// The navbar's search box: results as you type, Enter or a click opens one, "/" focuses it.
import React, { useEffect, useId, useRef, useState } from "react";
import { useHistory } from "@docusaurus/router";
import useBaseUrl from "@docusaurus/useBaseUrl";
import { find, loadIndex, sentence, whereOf, type Hit } from "@site/src/components/search";

export default function SearchBar(): React.JSX.Element {
  const baseUrl = useBaseUrl("/");
  const history = useHistory();
  const listId = useId();
  const input = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<Hit[]>([]);
  const [active, setActive] = useState(0);
  const [open, setOpen] = useState(false);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null;
      const typing = target && (target.isContentEditable || /^(input|textarea|select)$/i.test(target.tagName));
      if (event.key === "/" && !typing) {
        event.preventDefault();
        input.current?.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => {
    let current = true;
    if (!query.trim()) {
      setHits([]);
      return undefined;
    }
    loadIndex(baseUrl)
      .then((index) => {
        if (current) {
          setHits(find(index, query, { limit: 8 }));
          setActive(0);
          setFailed(false);
        }
      })
      .catch(() => current && setFailed(true));
    return () => {
      current = false;
    };
  }, [query, baseUrl]);

  const go = (url: string) => {
    setOpen(false);
    setQuery("");
    history.push(url);
  };
  const all = `${baseUrl}search?q=${encodeURIComponent(query.trim())}`;

  return (
    <div className="tqa-search" onBlur={(event) => !event.currentTarget.contains(event.relatedTarget) && setOpen(false)}>
      <input
        ref={input}
        type="search"
        className="tqa-search__input"
        placeholder="Search"
        aria-label="Search the documentation"
        role="combobox"
        aria-expanded={open && query.trim() !== ""}
        aria-controls={listId}
        aria-activedescendant={open && hits[active] ? `${listId}-${active}` : undefined}
        value={query}
        onFocus={() => {
          setOpen(true);
          loadIndex(baseUrl).catch(() => setFailed(true));
        }}
        onChange={(event) => {
          setQuery(event.target.value);
          setOpen(true);
        }}
        onKeyDown={(event) => {
          if (event.key === "ArrowDown") {
            event.preventDefault();
            setActive((index) => Math.min(index + 1, Math.max(hits.length - 1, 0)));
          } else if (event.key === "ArrowUp") {
            event.preventDefault();
            setActive((index) => Math.max(index - 1, 0));
          } else if (event.key === "Enter" && query.trim()) {
            event.preventDefault();
            go(hits[active] ? hits[active].url : all);
          } else if (event.key === "Escape") {
            setOpen(false);
            input.current?.blur();
          }
        }}
      />
      <kbd className="tqa-search__key" aria-hidden="true">
        /
      </kbd>
      {open && query.trim() !== "" && (
        <div className="tqa-search__panel">
          <ul id={listId} role="listbox" aria-label="Results" className="tqa-search__list">
            {hits.map((hit, index) => (
              <li
                key={hit.id}
                id={`${listId}-${index}`}
                role="option"
                aria-selected={index === active}
                className="tqa-search__hit"
                onMouseDown={(event) => event.preventDefault()}
                onMouseEnter={() => setActive(index)}
                onClick={() => go(hit.url)}
              >
                <span className="tqa-search__title">{hit.heading || hit.page}</span>
                <span className="tqa-search__where">{whereOf(hit)}</span>
                <span className="tqa-search__text">{sentence(hit.text, query)}{hit.more > 0 && <em className="tqa-search__more"> and {hit.more} more like it</em>}</span>
              </li>
            ))}
          </ul>
          <p className="tqa-search__foot">
            {failed ? (
              "Search could not load. Reload the page to try again."
            ) : hits.length ? (
              <a href={all} onMouseDown={(event) => event.preventDefault()} onClick={(event) => { event.preventDefault(); go(all); }}>
                All results for “{query.trim()}”
              </a>
            ) : (
              "Nothing found."
            )}
          </p>
        </div>
      )}
    </div>
  );
}
