from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.layer import Layer
from ..types import UNSET, Unset
from typing import cast

if TYPE_CHECKING:
  from ..models.conflict_seen_view import ConflictSeenView





T = TypeVar("T", bound="PageSettingsConflictViewDataItem")



@_attrs_define
class PageSettingsConflictViewDataItem:
    """ A disagreement to settle (§2.7).

        Attributes:
            layer (Layer): Where a value is set, from lowest to highest.
            target (str):
            service (str):
            key (str):
            secret (bool): A secret's values are never shown, only that they differ.
            seen (list[ConflictSeenView]):
            status (str): `open` or `settled`.
            id (int | None | Unset): Its number; none in a dry run's answer.
            kept (Any | Unset): The value in force when it was found, which stands until settled.
            import_id (int | None | Unset):
            found_at (None | str | Unset):
            settled_at (None | str | Unset):
            settled_by (None | str | Unset):
            resolution (None | str | Unset): `keep` or `value`.
            change_id (int | None | Unset): The change that set the value it was settled with.
     """

    layer: Layer
    target: str
    service: str
    key: str
    secret: bool
    seen: list[ConflictSeenView]
    status: str
    id: int | None | Unset = UNSET
    kept: Any | Unset = UNSET
    import_id: int | None | Unset = UNSET
    found_at: None | str | Unset = UNSET
    settled_at: None | str | Unset = UNSET
    settled_by: None | str | Unset = UNSET
    resolution: None | str | Unset = UNSET
    change_id: int | None | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.conflict_seen_view import ConflictSeenView # noqa: PLC0415
        layer = self.layer.value

        target = self.target

        service = self.service

        key = self.key

        secret = self.secret

        seen = []
        for seen_item_data in self.seen:
            seen_item = seen_item_data.to_dict()
            seen.append(seen_item)



        status = self.status

        id: int | None | Unset
        if isinstance(self.id, Unset):
            id = UNSET
        else:
            id = self.id

        kept = self.kept

        import_id: int | None | Unset
        if isinstance(self.import_id, Unset):
            import_id = UNSET
        else:
            import_id = self.import_id

        found_at: None | str | Unset
        if isinstance(self.found_at, Unset):
            found_at = UNSET
        else:
            found_at = self.found_at

        settled_at: None | str | Unset
        if isinstance(self.settled_at, Unset):
            settled_at = UNSET
        else:
            settled_at = self.settled_at

        settled_by: None | str | Unset
        if isinstance(self.settled_by, Unset):
            settled_by = UNSET
        else:
            settled_by = self.settled_by

        resolution: None | str | Unset
        if isinstance(self.resolution, Unset):
            resolution = UNSET
        else:
            resolution = self.resolution

        change_id: int | None | Unset
        if isinstance(self.change_id, Unset):
            change_id = UNSET
        else:
            change_id = self.change_id


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "layer": layer,
            "target": target,
            "service": service,
            "key": key,
            "secret": secret,
            "seen": seen,
            "status": status,
        })
        if id is not UNSET:
            field_dict["id"] = id
        if kept is not UNSET:
            field_dict["kept"] = kept
        if import_id is not UNSET:
            field_dict["import_id"] = import_id
        if found_at is not UNSET:
            field_dict["found_at"] = found_at
        if settled_at is not UNSET:
            field_dict["settled_at"] = settled_at
        if settled_by is not UNSET:
            field_dict["settled_by"] = settled_by
        if resolution is not UNSET:
            field_dict["resolution"] = resolution
        if change_id is not UNSET:
            field_dict["change_id"] = change_id

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.conflict_seen_view import ConflictSeenView # noqa: PLC0415
        d = dict(src_dict)
        layer = Layer(d.pop("layer"))




        target = d.pop("target")

        service = d.pop("service")

        key = d.pop("key")

        secret = d.pop("secret")

        seen = []
        _seen = d.pop("seen")
        for seen_item_data in (_seen):
            seen_item = ConflictSeenView.from_dict(seen_item_data)



            seen.append(seen_item)


        status = d.pop("status")

        def _parse_id(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        id = _parse_id(d.pop("id", UNSET))


        kept = d.pop("kept", UNSET)

        def _parse_import_id(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        import_id = _parse_import_id(d.pop("import_id", UNSET))


        def _parse_found_at(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        found_at = _parse_found_at(d.pop("found_at", UNSET))


        def _parse_settled_at(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        settled_at = _parse_settled_at(d.pop("settled_at", UNSET))


        def _parse_settled_by(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        settled_by = _parse_settled_by(d.pop("settled_by", UNSET))


        def _parse_resolution(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        resolution = _parse_resolution(d.pop("resolution", UNSET))


        def _parse_change_id(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        change_id = _parse_change_id(d.pop("change_id", UNSET))


        page_settings_conflict_view_data_item = cls(
            layer=layer,
            target=target,
            service=service,
            key=key,
            secret=secret,
            seen=seen,
            status=status,
            id=id,
            kept=kept,
            import_id=import_id,
            found_at=found_at,
            settled_at=settled_at,
            settled_by=settled_by,
            resolution=resolution,
            change_id=change_id,
        )


        page_settings_conflict_view_data_item.additional_properties = d
        return page_settings_conflict_view_data_item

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
