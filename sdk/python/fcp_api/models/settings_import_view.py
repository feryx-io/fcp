from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast

if TYPE_CHECKING:
  from ..models.import_write_view import ImportWriteView
  from ..models.restart_notice_view import RestartNoticeView
  from ..models.settings_change_view import SettingsChangeView
  from ..models.settings_conflict_view import SettingsConflictView
  from ..models.skipped_view import SkippedView





T = TypeVar("T", bound="SettingsImportView")



@_attrs_define
class SettingsImportView:
    """ What an import did, or would do.

        Attributes:
            dry_run (bool):
            source (str): `file`, `export` or `config_settings` (the admin's once-only import
                of the old store).
            writes (list[ImportWriteView]):
            unchanged (list[str]): Keys already set to the value found.
            conflicts (list[SettingsConflictView]): Disagreements left for an administrator to settle.
            skipped (list[SkippedView]): Keys left out, and why: bootstrap, never read, content, a node's
                own setting in a shared row, an environment variable, a lifeline
                not confirmed, or (from `config_settings`) a value its service
                would refuse.
            restart (list[RestartNoticeView]): The known nodes a restart-only key it writes concerns.
            already_imported (bool): The import was made once before and was not made again.
            import_id (int | None | Unset): The import's number; none for a dry run, or one made before.
            change (None | SettingsChangeView | Unset):
     """

    dry_run: bool
    source: str
    writes: list[ImportWriteView]
    unchanged: list[str]
    conflicts: list[SettingsConflictView]
    skipped: list[SkippedView]
    restart: list[RestartNoticeView]
    already_imported: bool
    import_id: int | None | Unset = UNSET
    change: None | SettingsChangeView | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.import_write_view import ImportWriteView # noqa: PLC0415
        from ..models.restart_notice_view import RestartNoticeView # noqa: PLC0415
        from ..models.settings_change_view import SettingsChangeView # noqa: PLC0415
        from ..models.settings_conflict_view import SettingsConflictView # noqa: PLC0415
        from ..models.skipped_view import SkippedView # noqa: PLC0415
        dry_run = self.dry_run

        source = self.source

        writes = []
        for writes_item_data in self.writes:
            writes_item = writes_item_data.to_dict()
            writes.append(writes_item)



        unchanged = self.unchanged



        conflicts = []
        for conflicts_item_data in self.conflicts:
            conflicts_item = conflicts_item_data.to_dict()
            conflicts.append(conflicts_item)



        skipped = []
        for skipped_item_data in self.skipped:
            skipped_item = skipped_item_data.to_dict()
            skipped.append(skipped_item)



        restart = []
        for restart_item_data in self.restart:
            restart_item = restart_item_data.to_dict()
            restart.append(restart_item)



        already_imported = self.already_imported

        import_id: int | None | Unset
        if isinstance(self.import_id, Unset):
            import_id = UNSET
        else:
            import_id = self.import_id

        change: dict[str, Any] | None | Unset
        if isinstance(self.change, Unset):
            change = UNSET
        elif isinstance(self.change, SettingsChangeView):
            change = self.change.to_dict()
        else:
            change = self.change


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "dry_run": dry_run,
            "source": source,
            "writes": writes,
            "unchanged": unchanged,
            "conflicts": conflicts,
            "skipped": skipped,
            "restart": restart,
            "already_imported": already_imported,
        })
        if import_id is not UNSET:
            field_dict["import_id"] = import_id
        if change is not UNSET:
            field_dict["change"] = change

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.import_write_view import ImportWriteView # noqa: PLC0415
        from ..models.restart_notice_view import RestartNoticeView # noqa: PLC0415
        from ..models.settings_change_view import SettingsChangeView # noqa: PLC0415
        from ..models.settings_conflict_view import SettingsConflictView # noqa: PLC0415
        from ..models.skipped_view import SkippedView # noqa: PLC0415
        d = dict(src_dict)
        dry_run = d.pop("dry_run")

        source = d.pop("source")

        writes = []
        _writes = d.pop("writes")
        for writes_item_data in (_writes):
            writes_item = ImportWriteView.from_dict(writes_item_data)



            writes.append(writes_item)


        unchanged = cast(list[str], d.pop("unchanged"))


        conflicts = []
        _conflicts = d.pop("conflicts")
        for conflicts_item_data in (_conflicts):
            conflicts_item = SettingsConflictView.from_dict(conflicts_item_data)



            conflicts.append(conflicts_item)


        skipped = []
        _skipped = d.pop("skipped")
        for skipped_item_data in (_skipped):
            skipped_item = SkippedView.from_dict(skipped_item_data)



            skipped.append(skipped_item)


        restart = []
        _restart = d.pop("restart")
        for restart_item_data in (_restart):
            restart_item = RestartNoticeView.from_dict(restart_item_data)



            restart.append(restart_item)


        already_imported = d.pop("already_imported")

        def _parse_import_id(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        import_id = _parse_import_id(d.pop("import_id", UNSET))


        def _parse_change(data: object) -> None | SettingsChangeView | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                change_type_0 = SettingsChangeView.from_dict(data)



                return change_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(None | SettingsChangeView | Unset, data)

        change = _parse_change(d.pop("change", UNSET))


        settings_import_view = cls(
            dry_run=dry_run,
            source=source,
            writes=writes,
            unchanged=unchanged,
            conflicts=conflicts,
            skipped=skipped,
            restart=restart,
            already_imported=already_imported,
            import_id=import_id,
            change=change,
        )


        settings_import_view.additional_properties = d
        return settings_import_view

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
