// Search: a dropdown of matches in the header, and the filters of the all packages page.
(() => {
  const params = new URLSearchParams(location.search);
  // the header's, and the home page's own
  const inputs = [...document.querySelectorAll("[data-search]")];
  let index;
  const load = () => (index ??= fetch("/search.json").then((r) => r.json()));

  const score = (pkg, terms) => {
    const id = pkg.package.toLowerCase();
    const text = `${id} ${pkg.description.toLowerCase()}`;
    if (!terms.every((t) => text.includes(t))) return 0;
    return terms.reduce((s, t) => s + (id === t ? 8 : id.includes(t) ? 4 : 1), 0);
  };

  // each search is a combobox: focus stays in its input while the arrow keys move through the
  // matches, which the input points to with `aria-activedescendant`, so a screen reader says each
  for (const [n, input] of inputs.entries()) {
    const list = document.createElement("ul");
    list.className = "suggest";
    list.id = `suggest-${n}`;
    list.setAttribute("role", "listbox");
    list.setAttribute("aria-label", "Matching packages");
    list.hidden = true;
    // how many match, said once the matches change
    const status = document.createElement("span");
    status.className = "visually-hidden";
    status.setAttribute("role", "status");
    input.after(list, status);
    input.setAttribute("role", "combobox");
    input.setAttribute("aria-autocomplete", "list");
    input.setAttribute("aria-controls", list.id);
    input.setAttribute("aria-expanded", "false");
    input.value = params.get("q") ?? "";

    let active = -1;
    const options = () => [...list.querySelectorAll("[role=option]")];
    const open = (shown) => {
      list.hidden = !shown;
      input.setAttribute("aria-expanded", String(shown));
      if (!shown) select(-1);
    };
    // highlights a match, or none, and scrolls it into view
    const select = (i) => {
      const all = options();
      active = i;
      all.forEach((o, j) => o.setAttribute("aria-selected", String(j === i)));
      if (all[i]) {
        input.setAttribute("aria-activedescendant", all[i].id);
        all[i].scrollIntoView({ block: "nearest" });
      } else {
        input.removeAttribute("aria-activedescendant");
      }
    };

    const render = async () => {
      const terms = input.value.toLowerCase().split(/\s+/).filter(Boolean);
      if (!terms.length) {
        status.textContent = "";
        return open(false);
      }
      const matches = (await load())
        .map((pkg) => [score(pkg, terms), pkg])
        .filter(([s]) => s > 0)
        .sort((a, b) => b[0] - a[0] || a[1].package.localeCompare(b[1].package))
        .slice(0, 8);
      list.replaceChildren(
        ...matches.map(([, pkg], i) => {
          const li = document.createElement("li");
          li.id = `${list.id}-${i}`;
          li.setAttribute("role", "option");
          li.setAttribute("aria-selected", "false");
          const a = document.createElement("a");
          a.href = pkg.url;
          // the input keeps the focus, so the matches aren't in the tab order
          a.tabIndex = -1;
          // its kind by its icon, as a card shows it, a composition's badged, and said
          const shown = pkg.icon ?? pkg.kind;
          const icon = document.createElement("template");
          icon.innerHTML = window.directory?.icon(shown) ?? "";
          const kind = document.createElement("span");
          kind.className = "visually-hidden";
          kind.textContent = `${shown} `;
          const code = document.createElement("code");
          code.textContent = pkg.package;
          const desc = document.createElement("span");
          desc.className = "dim";
          desc.textContent = pkg.description;
          a.append(icon.content, kind, code, desc);
          li.append(a);
          return li;
        }),
      );
      active = -1;
      input.removeAttribute("aria-activedescendant");
      status.textContent = matches.length ? `${matches.length} package${matches.length === 1 ? "" : "s"} match` : "No packages match";
      open(matches.length > 0);
    };

    input.addEventListener("focus", load, { once: true });
    input.addEventListener("input", render);
    input.addEventListener("blur", () => open(false));
    // a click on a match follows its link without the input losing its focus first, which would
    // close the list before the click lands
    list.addEventListener("mousedown", (e) => e.preventDefault());
    input.addEventListener("keydown", (e) => {
      const count = options().length;
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        // a closed list opens again, e.g. after Escape
        if (list.hidden) {
          if (count) open(true);
          else render();
          return;
        }
        if (!count) return;
        // past either end, back to the input's own text
        const next = e.key === "ArrowDown" ? active + 1 : active - 1;
        select(next >= count ? -1 : next < -1 ? count - 1 : next);
      } else if (e.key === "Enter" && !list.hidden && active >= 0) {
        e.preventDefault();
        const link = options()[active].querySelector("a");
        if (e.metaKey || e.ctrlKey) window.open(link.href, "_blank");
        else location.href = link.href;
      } else if (e.key === "Escape") {
        // the first closes the matches, the next leaves the search
        if (!list.hidden) open(false);
        else input.blur();
      }
    });
  }
  // `/` focuses the page's own search, else the header's
  document.addEventListener("keydown", (e) => {
    if (inputs.length && e.key === "/" && !/^(INPUT|SELECT|TEXTAREA)$/.test(document.activeElement?.tagName)) {
      e.preventDefault();
      inputs.at(-1).focus();
    }
  });

  const filters = document.querySelector("[data-filters]");
  if (filters) {
    const text = filters.querySelector("[data-filter-text]");
    const kind = filters.querySelector("[data-filter-kind]");
    const namespace = filters.querySelector("[data-filter-namespace]");
    const count = filters.querySelector("[data-filter-count]");
    const empty = document.querySelector("[data-filter-empty]");
    const cards = [...document.querySelectorAll("[data-filtered] .card")];
    text.value = params.get("q") ?? "";
    kind.value = params.get("kind") ?? "";
    namespace.value = params.get("namespace") ?? "";

    const apply = () => {
      const terms = text.value.toLowerCase().split(/\s+/).filter(Boolean);
      let shown = 0;
      for (const card of cards) {
        const visible =
          (!kind.value || card.dataset.kind === kind.value) &&
          (!namespace.value || card.dataset.namespace === namespace.value) &&
          terms.every((t) => card.dataset.text.includes(t));
        card.hidden = !visible;
        shown += visible;
      }
      count.textContent = `${shown} package${shown === 1 ? "" : "s"}`;
      empty.hidden = shown > 0;
      const next = new URLSearchParams();
      if (text.value) next.set("q", text.value);
      if (kind.value) next.set("kind", kind.value);
      if (namespace.value) next.set("namespace", namespace.value);
      history.replaceState(null, "", next.size ? `?${next}` : location.pathname);
    };
    for (const el of [text, kind, namespace]) el.addEventListener("input", apply);
    apply();
  }
})();
