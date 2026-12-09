#!/usr/bin/env python3

import json
import os
import sys
from time import monotonic
from urllib.error import HTTPError, URLError
from urllib.parse import parse_qs, quote, urlencode, urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener


API = "https://api.app.shortcut.com/api/v4/"
STORY_FIELDS = "id,app_url,name,updated_at,workflow_state,completed,started,blocked"


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def fetch_rows(token):
    opener = build_opener(NoRedirect())

    def get(path, timeout=15, **params):
        url = API + path
        if params:
            url += "?" + urlencode(params)
        request = Request(url, headers={"Authorization": f"Bearer {token}"})
        try:
            with opener.open(request, timeout=timeout) as response:
                return json.load(response)
        except TimeoutError:
            raise TimeoutError(f"{path.rsplit('/', 1)[-1]} timed out") from None

    who = get("whoami")["entity"]
    workspace = quote(who["workspace"]["slug"], safe="")
    member = who["member"]
    mention = member["mention_name"]
    response = get(f"{workspace}/stories/search", limit=100, fields=STORY_FIELDS,
                   query=f'owner:{mention} state:"In Progress"')
    active = (story for story in response["entities"]
              if story.get("started") and not story.get("completed"))
    recent = sorted(active, key=lambda story: story["updated_at"], reverse=True)[:40]
    stories = {story["id"]: story for story in recent}
    if not stories:
        return []
    history = f"{workspace}/stories/history"
    params = {"ids": ",".join(map(str, stories)), "limit": 100, "order_dir": "desc"}
    rows = {}
    history_deadline = monotonic() + 20
    for _ in range(5):
        remaining = history_deadline - monotonic()
        if remaining <= 0:
            break
        try:
            result = get(history, timeout=min(15, remaining), **params)
        except (OSError, ValueError):
            break
        for change in result.get("changes", []):
            if (change.get("actor") or {}).get("id") != member["id"]:
                continue
            story_id = change["entity"]["id"]
            if story_id in stories and story_id not in rows:
                rows[story_id] = format_row(stories[story_id])
                if len(rows) == len(stories):
                    return list(rows.values())
        cursor = parse_qs(urlsplit(result.get("next_page_url") or "").query).get("cursor")
        if not cursor:
            break
        params = {"cursor": cursor[0]}
    for story_id, story in stories.items():
        if story_id not in rows:
            rows[story_id] = format_row(story)
    return list(rows.values())


def format_row(story):
    if story.get("blocked"):
        status, color = "Blocked", "yellow"
    else:
        status, color = "In Progress", "peach"
    state = (story.get("workflow_state") or {}).get("name") or status
    return {
        "url": story["app_url"],
        "lines": [[{"text": " ".join(story["name"].split())}],
                  [{"text": " ".join(state.split()), "color": color}]],
    }


def main():
    token = os.environ.get("SHORTCUT_API_TOKEN")
    if not token:
        print("Shortcut refresh needs SHORTCUT_API_TOKEN", file=sys.stderr)
        return 1
    try:
        rows = fetch_rows(token)
    except HTTPError as error:
        print(f"Shortcut refresh failed (HTTP {error.code})", file=sys.stderr)
        return 1
    except TimeoutError as error:
        print(f"Shortcut refresh failed ({error})", file=sys.stderr)
        return 1
    except (KeyError, OSError, ValueError, TypeError) as error:
        detail = type(error.reason).__name__ if isinstance(error, URLError) else type(error).__name__
        if isinstance(error, KeyError):
            detail = f"missing field {error.args[0]}"
        print(f"Shortcut refresh failed ({detail})", file=sys.stderr)
        return 1
    for row in rows:
        print(json.dumps(row, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())
