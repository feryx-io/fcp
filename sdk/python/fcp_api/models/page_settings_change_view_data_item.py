from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast

if TYPE_CHECKING:
  from ..models.settings_entry_view import SettingsEntryView





T = TypeVar("T", bound="PageSettingsChangeViewDataItem")



@_attrs_define
class PageSettingsChangeViewDataItem:
    """ A change: keys saved together.

        Attributes:
            id (int): Its number, and the store's version after it.
            actor (str):
            at (str):
            entries (list[SettingsEntryView]):
            api_request_id (None | str | Unset): The request's `X-Request-Id`, as its audit row has it.
            reverts (int | None | Unset): The change it undid.
     """

    id: int
    actor: str
    at: str
    entries: list[SettingsEntryView]
    api_request_id: None | str | Unset = UNSET
    reverts: int | None | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.settings_entry_view import SettingsEntryView # noqa: PLC0415
        id = self.id

        actor = self.actor

        at = self.at

        entries = []
        for entries_item_data in self.entries:
            entries_item = entries_item_data.to_dict()
            entries.append(entries_item)



        api_request_id: None | str | Unset
        if isinstance(self.api_request_id, Unset):
            api_request_id = UNSET
        else:
            api_request_id = self.api_request_id

        reverts: int | None | Unset
        if isinstance(self.reverts, Unset):
            reverts = UNSET
        else:
            reverts = self.reverts


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "actor": actor,
            "at": at,
            "entries": entries,
        })
        if api_request_id is not UNSET:
            field_dict["api_request_id"] = api_request_id
        if reverts is not UNSET:
            field_dict["reverts"] = reverts

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.settings_entry_view import SettingsEntryView # noqa: PLC0415
        d = dict(src_dict)
        id = d.pop("id")

        actor = d.pop("actor")

        at = d.pop("at")

        entries = []
        _entries = d.pop("entries")
        for entries_item_data in (_entries):
            entries_item = SettingsEntryView.from_dict(entries_item_data)



            entries.append(entries_item)


        def _parse_api_request_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        api_request_id = _parse_api_request_id(d.pop("api_request_id", UNSET))


        def _parse_reverts(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        reverts = _parse_reverts(d.pop("reverts", UNSET))


        page_settings_change_view_data_item = cls(
            id=id,
            actor=actor,
            at=at,
            entries=entries,
            api_request_id=api_request_id,
            reverts=reverts,
        )


        page_settings_change_view_data_item.additional_properties = d
        return page_settings_change_view_data_item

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
