#!/usr/bin/env python3
"""Sends the API requests that are right but for one value, every value of a list of unlikely ones in every place.

usage: fuzz_api.py URL USER PASSWORD [--taken]

The server has to be a disposable one with at least three PDFs (documents 1 to 3). An error 500 is always a fault; the script
ends with 1 if there is any. With --taken it also lists what was accepted although it is of another kind than the right value:
look through that for values that are quietly taken for something else, such as "x" for none.
"""
import collections, copy, json, sys, urllib.error, urllib.parse, urllib.request

BASE, USER, PASSWORD = sys.argv[1:4]
TAKEN = "--taken" in sys.argv

VALUES = [None, True, 0, -1, 1, 2**31, 2**63 - 1, 2**64, -(2**63), 1.5, 1e308, "", "x", "1", "-1", "\0", "ä" * 300, "a" * 70000,
          "'; DROP TABLE x;--", "2025-13-45", "9999999-01-01", "%", [], [1], ["x"], [None], [[]], {}, {"a": 1}, {"id": 1},
          [{"field": 1, "value": 2}], {"view": 5}, '["AND",[]]', "{{", "\U0001f600"]
SHARED = {"view": {"users": [1], "groups": []}, "change": {"users": [], "groups": []}}
CHOICES = {"select_options": [{"id": "a", "label": "x"}]}
# "#" at the end of a name becomes a number, as names are taken only once
WRITES = [
    ("POST", "/api/tags/", {"name": "T#", "color": "#a6cee3", "match": "x", "matching_algorithm": 1, "is_insensitive": True, "is_inbox_tag": False, "owner": 1, "parent": None, "set_permissions": SHARED}),
    ("PATCH", "/api/tags/1/", {"name": "T#", "color": "#a6cee3", "match": "x", "matching_algorithm": 4, "owner": 1}),
    ("POST", "/api/correspondents/", {"name": "T#", "match": "x", "matching_algorithm": 5, "owner": None}),
    ("POST", "/api/storage_paths/", {"name": "T#", "path": "{{ title }}", "match": "", "matching_algorithm": 0}),
    ("PATCH", "/api/storage_paths/1/", {"name": "S", "path": "{{ created_year }}/{{ title }}"}),
    ("POST", "/api/storage_paths/test/", {"path": "{{ title }}", "document": 1}),
    ("POST", "/api/custom_fields/", {"name": "T#", "data_type": "select", "extra_data": CHOICES}),
    ("PATCH", "/api/custom_fields/1/", {"name": "F1", "extra_data": CHOICES}),
    ("PATCH", "/api/documents/1/", {"title": "x", "content": "y", "correspondent": None, "document_type": None, "storage_path": None, "tags": [1], "created": "2025-01-02", "archive_serial_number": None,
                                    "custom_fields": [{"field": 1, "value": "a"}], "owner": 1, "remove_inbox_tags": True, "set_permissions": SHARED}),
    ("PUT", "/api/documents/1/", {"title": "x", "tags": [1]}),
    ("POST", "/api/documents/1/notes/", {"note": "x"}),
    ("POST", "/api/documents/1/crops/", {"pages": [{"page": 1, "corners": [[0, 0], [1, 0], [1, 1], [0, 1]]}]}),
    ("POST", "/api/documents/3/looks/", {"look": "gray", "smooth": True, "pages": [1]}),
    ("POST", "/api/documents/selection_data/", {"documents": [1, 2], "filters": {"query": "x"}, "all": False}),
    ("POST", "/api/documents/bulk_download/", {"documents": [1, 2], "content": "both", "compression": "deflated", "follow_formatting": True}),
    ("POST", "/api/share_links/", {"document": 1, "expiration": "2030-01-01T00:00:00Z", "file_version": "original"}),
    ("POST", "/api/saved_views/", {"name": "v", "sort_field": "created", "sort_reverse": True, "page_size": 25, "display_mode": "table", "display_fields": ["title"], "filter_rules": [{"rule_type": 6, "value": "1"}], "icon": "bank"}),
    ("POST", "/api/groups/", {"name": "T#", "permissions": ["view_document"]}),
    ("POST", "/api/users/", {"username": "u#", "password": "Long-enough-1", "email": "a@b.cc", "first_name": "a", "last_name": "b", "is_staff": False, "is_active": True, "is_superuser": False, "groups": [1], "user_permissions": ["view_document"]}),
    ("PATCH", "/api/users/2/", {"username": "u2", "email": "a@b.cc", "groups": [1], "user_permissions": []}),
    ("PATCH", "/api/profile/", {"first_name": "x", "last_name": "y", "email": "a@b.cc"}),
    ("POST", "/api/ui_settings/", {"settings": {"x": 1}}),
    ("POST", "/api/tasks/acknowledge/", {"tasks": [1]}),
    ("POST", "/api/bulk_edit_objects/", {"objects": [1], "object_type": "tags", "operation": "set_permissions", "owner": 1, "permissions": SHARED, "merge": True}),
    ("PATCH", "/api/config/1/", {"mode": "skip", "language": "deu", "app_title": "x", "filename_format": "{title}", "empty_trash_delay": 30, "consumer_recursive": True}),
    ("PATCH", "/api/backup/", {"settings": {"schedule": {"enabled": False, "time": "02:30", "weekdays": [1]}, "local": {"enabled": True, "keep_last": 3, "include_thumbnails": True}, "pbs": {"enabled": False, "backup_id": "x", "prune": {"enabled": False, "keep_last": 1}}}}),
    ("POST", "/api/compose/memo/", {"title": "t", "line": "l", "text": "# x\n- y", "look": {"font": "sans", "size": 11, "paper": "a4"}}),
    ("POST", "/api/compose/letter/", {"sender": "a", "contact": "b", "recipient": "c", "place_date": "d", "subject": "e", "text": "f", "look": {}}),
] + [("POST", "/api/documents/bulk_edit/", {"documents": docs, "method": method, "parameters": p}) for docs, method, p in [
    ([3], "set_correspondent", {"correspondent": None}), ([3], "set_document_type", {"document_type": None}), ([3], "set_storage_path", {"storage_path": None}),
    ([3], "add_tag", {"tag": 1}), ([3], "remove_tag", {"tag": 1}), ([3], "modify_tags", {"add_tags": [1], "remove_tags": []}),
    ([3], "modify_custom_fields", {"add_custom_fields": {"1": "a"}, "remove_custom_fields": [2]}), ([3], "set_permissions", {"owner": 1, "set_permissions": SHARED, "merge": False}),
    ([3], "reprocess", {}), ([3], "rotate", {"degrees": 90}), ([3, 2], "merge", {"metadata_document_id": 3, "delete_originals": False}), ([3], "split", {"pages": "1", "delete_originals": False}),
    ([3], "delete_pages", {"pages": [9]}), ([3], "edit_pdf", {"operations": [{"page": 1, "rotate": 90, "doc": 0}], "update_document": False, "include_metadata": True}),
    ([3], "remove_password", {"password": "x"}), ([3], "clean_up", {"look": "gray", "smooth": False}),
]]
LISTS = ["/api/documents/", "/api/tags/", "/api/tasks/", "/api/saved_views/", "/api/users/", "/api/search/", "/api/search/autocomplete/", "/api/share_links/", "/api/trash/", "/api/custom_fields/",
         "/api/documents/1/suggestions/", "/api/documents/1/thumb/", "/api/documents/1/preview/"]
PARAMETERS = """page page_size ordering query text title_search search id__in tags__id__all tags__id__none correspondent__id document_type__isnull storage_path__id__in created__date__gte created__month created__year added__date__lt
modified__gt archive_serial_number__gt custom_field_query custom_fields__id__all more_like_id owner__id__in owner__isnull checksum__iexact is_tagged is_in_inbox has_custom_fields name__icontains full_perms fields
truncate_content term limit task_id status acknowledged original v""".split()

token = None


def sign_in():
    global token
    token = None
    token = json.loads(send("POST", "/api/token/", {"username": USER, "password": PASSWORD})[1])["token"]


def send(method, path, body=None):
    headers = {"Authorization": "Token " + token} if token else {}
    data = None
    if body is not None:
        headers["Content-Type"], data = "application/json", json.dumps(body).encode()
    r = urllib.request.Request(BASE.rstrip("/") + path, data=data, method=method, headers=headers)
    try:
        with urllib.request.urlopen(r, timeout=120) as a:
            return a.status, a.read()
    except urllib.error.HTTPError as e:
        return e.code, e.read()
    except OSError as e:  # the connection ended: as bad as an error 500
        return 0, str(e).encode()


answers, faults, number = collections.Counter(), {}, 0


def attempt(method, path, body, what):
    status, text = send(method, path, body)
    answers[status] += 1
    if status in (0, 500):
        faults.setdefault((method, path.split("?")[0], what), (path[:200], json.dumps(body)[:300], text[:200]))
    return status


def places(x, at=()):
    yield at
    for k, v in x.items() if isinstance(x, dict) else enumerate(x) if isinstance(x, list) else ():
        yield from places(v, at + (k,))


def exchanged(body, at, value):
    if not at:
        return value
    body = copy.deepcopy(body)
    inner = body
    for k in at[:-1]:
        inner = inner[k]
    inner[at[-1]] = value
    return body


def fresh(body):
    global number
    number += 1
    return json.loads(json.dumps(body).replace('#"', f'{number}"'))


sign_in()
for method, path, body in WRITES:
    title = f"{method} {path} {body.get('method', '')}"
    if attempt(method, path, fresh(body), "right") >= 400:
        print("refused as it should be right:", title)
    for at in places(body):
        right = body
        for k in at:
            right = right[k]
        taken = [v for v in VALUES if attempt(method, path, exchanged(fresh(body), at, v), ".".join(map(str, at))) < 300]
        odd = [v for v in taken if type(v) is not type(right)]
        if TAKEN and at and odd:
            print(title, ".".join(map(str, at)), "takes", json.dumps(odd)[:200])
for path in LISTS:
    for p in PARAMETERS:
        for v in VALUES:
            v = v if isinstance(v, str) else json.dumps(v)
            attempt("GET", path + "?" + urllib.parse.urlencode({p: v[:900]}), None, p)
print(sum(answers.values()), "requests, answered with", dict(answers))
for (method, path, what), detail in faults.items():
    print("FAULT", method, path, what, *detail, sep="\n    ")
sys.exit(bool(faults))
