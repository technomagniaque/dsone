import { useCallback } from "react";
import { Play } from "lucide-react";
import {
  catalogArtist,
  catalogArtistAlbums,
  catalogCollection,
  catalogTracks,
  type CatalogEntry,
  type CatalogPage,
  type CollectionKind,
} from "../../../api/spotifyCatalog";
import type { SpotifyCatalogPage } from "../../../types";
import PageContainer from "../../PageContainer";
import ConnectLibrary from "./ConnectLibrary";
import { useCatalogConnection } from "./SpotifyCatalog";
import {
  accentButton,
  Cover,
  EntryList,
  Failure,
  Loading,
  SaveButton,
  SpotifyLink,
} from "./parts";
import { useCatalogActions, useCatalogData, useSaved } from "./useCatalog";

function Header({ entry }: { entry: CatalogEntry }) {
  const { play, open } = useCatalogActions();
  const { saved, toggle } = useSaved([entry]);
  const facts = [
    entry.owner,
    entry.year,
    entry.total !== null &&
      `${entry.total} ${entry.total === 1 ? "track" : "tracks"}`,
  ].filter(Boolean);
  return (
    <header className="flex items-end gap-6 mb-8">
      <Cover entry={entry} className="w-48 h-48 shrink-0 rounded-lg" />
      <div className="min-w-0 flex flex-col gap-2">
        <p className="text-[12px] text-th-text-muted first-letter:uppercase">
          {entry.kind} on Spotify
        </p>
        <h1 className="text-[28px] font-extrabold text-th-text-primary">
          {entry.name}
        </h1>
        {entry.artists.length > 0 && (
          <p className="flex flex-wrap gap-x-3 text-[14px] text-th-text-secondary">
            {entry.artists.map((a) => (
              <button
                key={a.id || a.name}
                className="hover:underline"
                onClick={() => open("artist", a.id)}
              >
                {a.name}
              </button>
            ))}
          </p>
        )}
        <p className="text-[12.5px] text-th-text-muted">{facts.join(" · ")}</p>
        <div className="flex items-center gap-4 mt-2">
          <button
            className={accentButton}
            disabled={!entry.playable}
            onClick={() => play(entry)}
          >
            <Play size={15} fill="currentColor" />
            Play
          </button>
          <SaveButton
            entry={entry}
            saved={saved[entry.uri]}
            onToggle={(uri) => void toggle(uri)}
          />
          <SpotifyLink entry={entry} label />
        </div>
      </div>
    </header>
  );
}

function CollectionDetail({ kind, id }: { kind: CollectionKind; id: string }) {
  const load = useCallback(() => catalogCollection(kind, id), [kind, id]);
  const { data, error, retry } = useCatalogData(load);
  if (error) return <Failure message={error} onRetry={retry} />;
  if (!data) return <Loading />;
  return (
    <>
      <Header entry={data.entry} />
      {data.tracks ? (
        <EntryList
          first={data.tracks}
          empty="Nothing in here yet."
          within={data.entry.uri}
          loadMore={(cursor) => catalogTracks(kind, id, cursor)}
        />
      ) : (
        <p className="text-[13px] text-th-text-muted">
          Spotify does not share the list of tracks. You can still play it.
        </p>
      )}
    </>
  );
}

function ArtistDetail({ id }: { id: string }) {
  const load = useCallback(
    (): Promise<[CatalogEntry, CatalogPage]> =>
      Promise.all([catalogArtist(id), catalogArtistAlbums(id, null)]),
    [id],
  );
  const { data, error, retry } = useCatalogData(load);
  if (error) return <Failure message={error} onRetry={retry} />;
  if (!data) return <Loading />;
  return (
    <>
      <Header entry={data[0]} />
      <h2 className="text-[15px] font-bold text-th-text-primary mb-3">
        Albums and singles
      </h2>
      <EntryList
        first={data[1]}
        empty="No albums."
        loadMore={(cursor) => catalogArtistAlbums(id, cursor)}
      />
    </>
  );
}

/** An album, a playlist or an artist of Spotify's catalogue. */
export default function SpotifyDetail({ page }: { page: SpotifyCatalogPage }) {
  const connection = useCatalogConnection();
  if (!connection) return null;
  return (
    <PageContainer className="px-6 py-6">
      {!connection.connected || connection.consentNeeded ? (
        <ConnectLibrary />
      ) : page.kind === "artist" ? (
        <ArtistDetail id={page.id} />
      ) : (
        <CollectionDetail kind={page.kind} id={page.id} />
      )}
    </PageContainer>
  );
}
