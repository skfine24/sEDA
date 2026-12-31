#!/usr/bin/env python3
"""Apply an sEDA-Routing placement/route plan to a real .kicad_pcb.

Embedded into the single-file `seda-routing` binary and executed with the Python
interpreter shipped with KiCad (pcbnew). Uses local staging, a backup, a
board-revision guard, fixed-footprint invariance checks and rollback.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import sys
import tempfile
import time
from pathlib import Path

try:
    import pcbnew
except Exception as exc:  # pragma: no cover - depends on KiCad install
    print(json.dumps({"ok": False, "error": f"pcbnew import failed: {exc}"}))
    sys.exit(1)


def mm(value: float) -> int:
    return int(round(float(value) * 1_000_000))


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def copper_layer_names(board) -> list[str]:
    """Copper layer names in top-to-bottom stack order."""
    cu_stack = board.GetEnabledLayers().CuStack()
    return [board.GetLayerName(layer) for layer in cu_stack]


def footprint_state(fp) -> dict:
    pos = fp.GetPosition()
    return {
        "x": round(pos.x / 1_000_000.0, 6),
        "y": round(pos.y / 1_000_000.0, 6),
        "rotation": round(fp.GetOrientationDegrees(), 6),
        "side": "bottom" if fp.IsFlipped() else "top",
    }


def find_footprint(board, reference: str):
    for fp in board.GetFootprints():
        if fp.GetReference() == reference:
            return fp
    return None


def _rect_mm(bb) -> tuple:
    return (
        bb.GetLeft() / 1_000_000.0,
        bb.GetTop() / 1_000_000.0,
        bb.GetRight() / 1_000_000.0,
        bb.GetBottom() / 1_000_000.0,
    )


def _rects_overlap(a: tuple, b: tuple, margin: float = 0.0) -> bool:
    return not (
        a[2] + margin <= b[0]
        or b[2] + margin <= a[0]
        or a[3] + margin <= b[1]
        or b[3] + margin <= a[1]
    )


def relocate_moved_references(board, moved_refs: list) -> int:
    """Move reference designators of moved footprints off foreign silkscreen,
    pads and board text. Returns the number of reference texts relocated.

    Only reference texts of footprints that were moved by the placement plan
    are touched; every other item on the board is an obstacle. If no legal
    nearby position is found the text is left unchanged.
    """
    if not moved_refs:
        return 0
    silk_layers = (pcbnew.F_SilkS, pcbnew.B_SilkS)
    try:
        board_bb = _rect_mm(board.GetBoardEdgesBoundingBox())
    except Exception:
        board_bb = None
    fps = list(board.GetFootprints())

    def obstacles_for(own_ref: str) -> list:
        obs = []
        for fp in fps:
            name = fp.GetReference()
            if name != own_ref:
                try:
                    obs.append(_rect_mm(fp.GetBoundingBox(False, False)))
                except Exception:
                    pass
            for pad in fp.Pads():
                try:
                    obs.append(_rect_mm(pad.GetBoundingBox()))
                except Exception:
                    pass
            for field in (fp.Reference(), fp.Value()):
                try:
                    if not field.IsVisible():
                        continue
                    if field.GetLayer() not in silk_layers:
                        continue
                    if name == own_ref and field is fp.Reference():
                        continue
                    obs.append(_rect_mm(field.GetBoundingBox()))
                except Exception:
                    pass
        for drawing in board.GetDrawings():
            try:
                if drawing.GetLayer() in silk_layers:
                    if hasattr(drawing, "IsVisible") and not drawing.IsVisible():
                        continue
                    obs.append(_rect_mm(drawing.GetBoundingBox()))
            except Exception:
                pass
        return obs

    def legal(rect: tuple, obs: list) -> bool:
        if board_bb is not None:
            if (
                rect[0] < board_bb[0] + 0.2
                or rect[1] < board_bb[1] + 0.2
                or rect[2] > board_bb[2] - 0.2
                or rect[3] > board_bb[3] - 0.2
            ):
                return False
        return not any(_rects_overlap(rect, o, 0.12) for o in obs)

    moved = 0
    for ref_name in sorted(set(moved_refs)):
        fp = find_footprint(board, ref_name)
        if fp is None:
            continue
        field = fp.Reference()
        try:
            if not field.IsVisible():
                continue
            current = _rect_mm(field.GetBoundingBox())
        except Exception:
            continue
        obs = obstacles_for(ref_name)
        if legal(current, obs):
            continue
        w = current[2] - current[0]
        h = current[3] - current[1]
        try:
            body = _rect_mm(fp.GetBoundingBox(False, False))
        except Exception:
            continue
        gap = 0.25
        x0, y0, x1, y1 = body
        candidates = [
            ((x0 + x1) / 2.0, y0 - gap - h / 2.0),          # above centre
            ((x0 + x1) / 2.0, y1 + gap + h / 2.0),          # below centre
            (x0 - gap - w / 2.0, (y0 + y1) / 2.0),          # left centre
            (x1 + gap + w / 2.0, (y0 + y1) / 2.0),          # right centre
            (x0 + w / 2.0, y0 - gap - h / 2.0),             # above left
            (x1 - w / 2.0, y0 - gap - h / 2.0),             # above right
            (x0 + w / 2.0, y1 + gap + h / 2.0),             # below left
            (x1 - w / 2.0, y1 + gap + h / 2.0),             # below right
        ]
        saved_pos = field.GetPosition()
        relocated = False
        for cx, cy in candidates:
            rect = (cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0)
            if not legal(rect, obs):
                continue
            field.SetPosition(pcbnew.VECTOR2I(mm(cx), mm(cy)))
            try:
                new_rect = _rect_mm(field.GetBoundingBox())
            except Exception:
                new_rect = rect
            if legal(new_rect, obs):
                relocated = True
                break
            field.SetPosition(saved_pos)
        if relocated:
            moved += 1
    return moved


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--board", required=True)
    parser.add_argument("--placement", default="")
    parser.add_argument("--route", default="")
    parser.add_argument("--no-refill", action="store_true")
    parser.add_argument("--no-backup", action="store_true")
    parser.add_argument("--clean-islands", action="store_true")
    args = parser.parse_args()

    board_path = Path(args.board).expanduser().resolve()
    placement = json.loads(Path(args.placement).read_text(encoding="utf-8-sig")) if args.placement else None
    route = json.loads(Path(args.route).read_text(encoding="utf-8-sig")) if args.route else None
    if placement is None and route is None:
        print(json.dumps({"ok": False, "error": "no placement or route plan supplied"}))
        return 1

    before_hash = sha256_file(board_path)
    for plan in (placement, route):
        if not plan:
            continue
        rev = plan.get("board_revision") or ""
        if rev and rev != before_hash:
            print(json.dumps({
                "ok": False,
                "error": "board revision mismatch: the board changed since the plan was generated",
                "plan_revision": rev,
                "board_revision": before_hash,
            }))
            return 1

    board = pcbnew.LoadBoard(str(board_path))
    cu_names = copper_layer_names(board)
    fixed_refs = set()
    if placement:
        fixed_refs.update(placement.get("fixed") or [])
    if route:
        fixed_refs.update(route.get("fixed") or [])

    # Record fixed footprint states before any edits.
    fixed_before = {}
    for fp in board.GetFootprints():
        ref = fp.GetReference()
        try:
            locked = bool(fp.IsLocked())
        except Exception:
            locked = False
        if locked or ref in fixed_refs:
            fixed_refs.add(ref)
            fixed_before[ref] = footprint_state(fp)

    report: dict = {
        "ok": False,
        "board": str(board_path),
        "placed": 0,
        "tracks_added": 0,
        "vias_added": 0,
        "old_copper_removed": 0,
        "refilled": False,
        "backup": None,
    }

    try:
        moved_refs = []
        affected_nets = set()
        if placement:
            for mv in placement.get("moves") or []:
                ref = mv["reference"]
                if ref in fixed_refs:
                    raise RuntimeError(f"refusing to move fixed footprint {ref}")
                fp = find_footprint(board, ref)
                if fp is None:
                    raise RuntimeError(f"footprint {ref} not found on board")
                before = footprint_state(fp)
                # Collect nets of the footprint before moving.
                for pad in fp.Pads():
                    net = pad.GetNet()
                    if net is not None and net.GetNetname():
                        affected_nets.add(net.GetNetname())
                want_bottom = mv.get("side", "top") == "bottom"
                if want_bottom != bool(fp.IsFlipped()):
                    fp.Flip(fp.GetPosition(), False)
                fp.SetPosition(pcbnew.VECTOR2I(mm(mv["x"]), mm(mv["y"])))
                try:
                    fp.SetOrientationDegrees(float(mv["rotation"]))
                except Exception:
                    fp.SetOrientation(pcbnew.EDA_ANGLE(float(mv["rotation"]), pcbnew.DEGREES_T))
                moved_refs.append(ref)
                # Any old copper of a moved part's net is now attached to stale
                # geometry; remove it explicitly and let the route plan re-add it.
                report["placed"] += 1
        report["moved"] = moved_refs

        planned_nets = set()
        declared_replaced_nets = set()
        if route:
            for track in route.get("tracks") or []:
                planned_nets.add(track["net"])
            for via in route.get("vias") or []:
                planned_nets.add(via["net"])
            for name in route.get("replaced_nets") or []:
                if isinstance(name, str) and name:
                    declared_replaced_nets.add(name)

        # Replace old copper for these disjoint groups:
        # - nets of moved footprints (their old copper is attached to stale geometry)
        # - nets declared in replaced_nets (selected for re-routing even when
        #   the plan ended up unrouted for them, so stale copper is not left)
        # When a route plan declares replaced_nets, it is authoritative: other
        # nets that merely appear in the plan (for example automatic plane
        # stitching vias) keep their existing copper, and the via is added.
        # Older plans without the list fall back to the nets in tracks/vias.
        if route and "replaced_nets" in route and declared_replaced_nets:
            replace_nets = set(affected_nets) | declared_replaced_nets
        else:
            replace_nets = set(affected_nets) | planned_nets | declared_replaced_nets
        if replace_nets:
            removed = 0
            for item in list(board.GetTracks()):
                net = item.GetNet()
                name = net.GetNetname() if net is not None else ""
                if name in replace_nets:
                    board.Remove(item)
                    removed += 1
            report["old_copper_removed"] = removed
            report["replaced_nets"] = sorted(replace_nets)

        added_tracks = 0
        added_vias = 0
        if route:
            layer_ids = [board.GetLayerID(name) for name in cu_names]
            for track in route.get("tracks") or []:
                net_name = track["net"]
                net = board.FindNet(net_name)
                if net is None:
                    raise RuntimeError(f"net {net_name} not found on board")
                idx = int(track["layer"])
                if idx < 0 or idx >= len(layer_ids):
                    raise RuntimeError(f"track layer index {idx} outside copper stack")
                layer_id = layer_ids[idx]
                pts = track["points"]
                for a, b in zip(pts, pts[1:]):
                    t = pcbnew.PCB_TRACK(board)
                    t.SetStart(pcbnew.VECTOR2I(mm(a["x"]), mm(a["y"])))
                    t.SetEnd(pcbnew.VECTOR2I(mm(b["x"]), mm(b["y"])))
                    t.SetWidth(mm(track["width"]))
                    t.SetLayer(layer_id)
                    t.SetNet(net)
                    board.Add(t)
                    added_tracks += 1
            for via in route.get("vias") or []:
                net = board.FindNet(via["net"])
                if net is None:
                    raise RuntimeError(f"net {via['net']} not found on board")
                spans = via.get("layers") or []
                top_idx = min(spans) if spans else 0
                bot_idx = max(spans) if spans else len(layer_ids) - 1
                if top_idx < 0 or bot_idx >= len(layer_ids):
                    raise RuntimeError("via layer span outside copper stack")
                v = pcbnew.PCB_VIA(board)
                v.SetPosition(pcbnew.VECTOR2I(mm(via["x"]), mm(via["y"])))
                v.SetWidth(mm(via["diameter"]))
                v.SetDrill(mm(via["drill"]))
                via_kind = str(via.get("kind") or "").strip().lower()
                if via_kind in ("micro", "microvia"):
                    v.SetViaType(pcbnew.VIATYPE_MICROVIA)
                elif (
                    via_kind in ("blind", "buried", "blind_buried")
                    or top_idx > 0
                    or bot_idx < len(layer_ids) - 1
                ):
                    v.SetViaType(pcbnew.VIATYPE_BLIND_BURIED)
                else:
                    v.SetViaType(pcbnew.VIATYPE_THROUGH)
                v.SetLayerPair(layer_ids[top_idx], layer_ids[bot_idx])
                v.SetNet(net)
                board.Add(v)
                added_vias += 1
            report["planned_nets"] = sorted(planned_nets)
            report["tracks_added"] = added_tracks
            report["vias_added"] = added_vias

        if placement and moved_refs:
            try:
                # Every visible reference designator is a candidate: moved
                # footprints get new conflicts, and an unmoved neighbour's text
                # can be overlapped by newly moved silkscreen graphics.
                all_refs = [fp.GetReference() for fp in board.GetFootprints()]
                report["silk_refs_moved"] = relocate_moved_references(board, all_refs)
            except Exception as exc:
                report["silk_refs_warning"] = f"{type(exc).__name__}: {exc}"

        if args.clean_islands:
            mode_updated = 0
            for zone in board.Zones():
                try:
                    if int(zone.GetIslandRemovalMode()) != int(pcbnew.ISLAND_REMOVAL_MODE_ALWAYS):
                        zone.SetIslandRemovalMode(pcbnew.ISLAND_REMOVAL_MODE_ALWAYS)
                        mode_updated += 1
                except Exception:
                    pass
            report["island_mode_updated"] = mode_updated

        if not args.no_refill:
            try:
                filler = pcbnew.ZONE_FILLER(board)
                filler.Fill(board.Zones())
                report["refilled"] = True
            except Exception as exc:
                report["refill_warning"] = f"{type(exc).__name__}: {exc}"

        # Zone fill summary: outline (island) count and isolated-island count per
        # zone/layer from KiCad's filled polygon cache.
        zone_fills = []
        total_islands = 0
        try:
            for zone in board.Zones():
                entry = {
                    "net": zone.GetNetname(),
                    "island_removal_mode": int(zone.GetIslandRemovalMode()),
                    "layers": [],
                }
                for layer in zone.GetLayerSet().Seq():
                    try:
                        if not zone.HasFilledPolysForLayer(layer):
                            continue
                        poly = zone.GetFilledPolysList(layer)
                        outlines = int(poly.OutlineCount())
                        islands = 0
                        for idx in range(outlines):
                            try:
                                if zone.IsIsland(layer, idx):
                                    islands += 1
                            except Exception:
                                pass
                        total_islands += islands
                        entry["layers"].append(
                            {
                                "layer": board.GetLayerName(layer),
                                "outlines": outlines,
                                "islands": islands,
                            }
                        )
                    except Exception:
                        pass
                if entry["layers"]:
                    zone_fills.append(entry)
        except Exception as exc:
            report["zone_fill_warning"] = f"{type(exc).__name__}: {exc}"
        report["zone_fills"] = zone_fills
        report["zone_island_count"] = total_islands

        # Stage locally, reload and verify before replacing the original.
        tmp_dir = Path(tempfile.mkdtemp(prefix="seda-routing-apply-"))
        staged = tmp_dir / board_path.name
        pcbnew.SaveBoard(str(staged), board)
        check = pcbnew.LoadBoard(str(staged))

        # Fixed footprint invariance.
        fixed_after = {}
        for ref in fixed_refs:
            fp = find_footprint(check, ref)
            if fp is None:
                raise RuntimeError(f"fixed footprint {ref} disappeared")
            fixed_after[ref] = footprint_state(fp)
        for ref, state in fixed_before.items():
            after = fixed_after.get(ref, {})
            if after.get("side") != state.get("side"):
                raise RuntimeError(
                    f"fixed footprint {ref} changed (side: {state.get('side')} -> {after.get('side')})"
                )
            for key in ("x", "y", "rotation"):
                if abs(float(after.get(key, 0)) - float(state.get(key, 0))) > 1e-4:
                    raise RuntimeError(
                        f"fixed footprint {ref} changed ({key}: {state.get(key)} -> {after.get(key)})"
                    )
        report["fixed_verified"] = len(fixed_before)

        # Verify placement round-trip.
        for mv in (placement.get("moves") if placement else []) or []:
            fp = find_footprint(check, mv["reference"])
            if fp is None:
                raise RuntimeError(f"moved footprint {mv['reference']} missing after save")
            st = footprint_state(fp)
            if abs(st["x"] - float(mv["x"])) > 1e-3 or abs(st["y"] - float(mv["y"])) > 1e-3:
                raise RuntimeError(
                    f"placement round-trip mismatch for {mv['reference']}: {st} vs {mv}"
                )

        # Copy the staged board into the destination directory first, then do a
        # same-directory os.replace. pcbnew still saves locally (safe on UNC),
        # and os.replace no longer crosses drives / UNC shares (WinError 17).
        same_dir_tmp = board_path.with_name(
            board_path.name + f".seda-routing-apply-{os.getpid()}.tmp"
        )
        shutil.copy2(staged, same_dir_tmp)
        backup_path = None
        try:
            if not args.no_backup:
                backup_path = board_path.with_name(
                    board_path.name + ".bak-" + time.strftime("%Y%m%d-%H%M%S")
                )
                shutil.copy2(board_path, backup_path)
                report["backup"] = str(backup_path)
            os.replace(same_dir_tmp, board_path)
        except Exception:
            try:
                same_dir_tmp.unlink()
            except OSError:
                pass
            raise
        try:
            shutil.rmtree(tmp_dir, ignore_errors=True)
        except Exception:
            pass
        report["ok"] = True
        report["new_revision"] = sha256_file(board_path)
        print(json.dumps(report, ensure_ascii=False))
        return 0
    except Exception as exc:
        report["error"] = f"{type(exc).__name__}: {exc}"
        print(json.dumps(report, ensure_ascii=False))
        return 1


if __name__ == "__main__":
    sys.exit(main())
