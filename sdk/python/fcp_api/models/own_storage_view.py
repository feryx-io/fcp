from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from typing import cast

if TYPE_CHECKING:
  from ..models.own_storage_view_kinds import OwnStorageViewKinds
  from ..models.storage_day import StorageDay





T = TypeVar("T", bound="OwnStorageView")



@_attrs_define
class OwnStorageView:
    """ A tenant's own storage and its daily history.

        Attributes:
            total_bytes (int):
            kinds (OwnStorageViewKinds):
            history (list[StorageDay]): Daily totals over the last 90 days, oldest first.
     """

    total_bytes: int
    kinds: OwnStorageViewKinds
    history: list[StorageDay]
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.own_storage_view_kinds import OwnStorageViewKinds # noqa: PLC0415
        from ..models.storage_day import StorageDay # noqa: PLC0415
        total_bytes = self.total_bytes

        kinds = self.kinds.to_dict()

        history = []
        for history_item_data in self.history:
            history_item = history_item_data.to_dict()
            history.append(history_item)




        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "total_bytes": total_bytes,
            "kinds": kinds,
            "history": history,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.own_storage_view_kinds import OwnStorageViewKinds # noqa: PLC0415
        from ..models.storage_day import StorageDay # noqa: PLC0415
        d = dict(src_dict)
        total_bytes = d.pop("total_bytes")

        kinds = OwnStorageViewKinds.from_dict(d.pop("kinds"))




        history = []
        _history = d.pop("history")
        for history_item_data in (_history):
            history_item = StorageDay.from_dict(history_item_data)



            history.append(history_item)


        own_storage_view = cls(
            total_bytes=total_bytes,
            kinds=kinds,
            history=history,
        )


        own_storage_view.additional_properties = d
        return own_storage_view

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
