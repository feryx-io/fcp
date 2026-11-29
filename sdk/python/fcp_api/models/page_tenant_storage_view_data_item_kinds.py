from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from typing import cast

if TYPE_CHECKING:
  from ..models.kind_view import KindView





T = TypeVar("T", bound="PageTenantStorageViewDataItemKinds")



@_attrs_define
class PageTenantStorageViewDataItemKinds:
    """ By kind: recordings, voicemail, conference_recordings, prompts,
    captures, exports.

     """

    additional_properties: dict[str, KindView] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.kind_view import KindView # noqa: PLC0415
        
        field_dict: dict[str, Any] = {}
        for prop_name, prop in self.additional_properties.items():
            field_dict[prop_name] = prop.to_dict()


        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.kind_view import KindView # noqa: PLC0415
        d = dict(src_dict)
        page_tenant_storage_view_data_item_kinds = cls(
        )


        additional_properties = {}
        for prop_name, prop_dict in d.items():
            additional_property = KindView.from_dict(prop_dict)



            additional_properties[prop_name] = additional_property

        page_tenant_storage_view_data_item_kinds.additional_properties = additional_properties
        return page_tenant_storage_view_data_item_kinds

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> KindView:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: KindView) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
