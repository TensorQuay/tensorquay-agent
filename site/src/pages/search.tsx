// All results for a query: /search?q=...
import React, { useEffect, useState } from "react";
import Layout from "@theme/Layout";
import Link from "@docusaurus/Link";
import useBaseUrl from "@docusaurus/useBaseUrl";
import { useLocation } from "@docusaurus/router";
import { find, loadIndex, sentence, whereOf, type Hit } from "@site/src/components/search";

export default function SearchPage(): React.JSX.Element {
  const baseUrl = useBaseUrl("/");
  const location = useLocation();
  const query = new URLSearchParams(location.search).get("q") ?? "";
  const [hits, setHits] = useState<Hit[] | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    setHits(null);
    loadIndex(baseUrl)
      .then((index) => setHits(find(index, query, { limit: 100, perPage: 5 })))
      .catch(() => setFailed(true));
  }, [query, baseUrl]);

  return (
    <Layout title={query ? `Search: ${query}` : "Search"} noFooter={false}>
      <main className="container margin-vert--lg tqa-results">
        <h1>{query ? `Results for “${query}”` : "Search"}</h1>
        {!query && <p>Type in the search box at the top of the page.</p>}
        {failed && <p>Search could not load. Reload the page to try again.</p>}
        {query && hits && <p className="tqa-results__count">{hits.length === 100 ? "The first 100 results" : `${hits.length} results`}</p>}
        {hits && (
          <ol className="tqa-results__list">
            {hits.map((hit) => (
              <li key={hit.id}>
                <Link to={hit.url} className="tqa-results__title">
                  {hit.heading || hit.page}
                </Link>
                <span className="tqa-results__where">{whereOf(hit)}</span>
                <p>
                  {sentence(hit.text, query, 240)}
                  {hit.more > 0 && <em className="tqa-search__more"> And {hit.more} more like it.</em>}
                </p>
              </li>
            ))}
          </ol>
        )}
      </main>
    </Layout>
  );
}
