from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="PageHeldNumberDataItem")



@_attrs_define
class PageHeldNumberDataItem:
    """ A number an account holds, beside what FCP knows of it (§3.4).

        Attributes:
            phone_number (str):
            provider_number_id (str): The provider's id for it.
            in_fcp (str): `here` (FCP has it, on this account), `elsewhere` (FCP has it,
                typed in or on another account) or `new`.
            on_connection (bool): Whether it rings on the account's connection now.
            rings_elsewhere (None | str | Unset): Where it rings instead (another trunk or connection, an app or URL):
                importing it takes it from there, so the import must confirm.
     """

    phone_number: str
    provider_number_id: str
    in_fcp: str
    on_connection: bool
    rings_elsewhere: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        phone_number = self.phone_number

        provider_number_id = self.provider_number_id

        in_fcp = self.in_fcp

        on_connection = self.on_connection

        rings_elsewhere: None | str | Unset
        if isinstance(self.rings_elsewhere, Unset):
            rings_elsewhere = UNSET
        else:
            rings_elsewhere = self.rings_elsewhere


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "phone_number": phone_number,
            "provider_number_id": provider_number_id,
            "in_fcp": in_fcp,
            "on_connection": on_connection,
        })
        if rings_elsewhere is not UNSET:
            field_dict["rings_elsewhere"] = rings_elsewhere

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        phone_number = d.pop("phone_number")

        provider_number_id = d.pop("provider_number_id")

        in_fcp = d.pop("in_fcp")

        on_connection = d.pop("on_connection")

        def _parse_rings_elsewhere(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        rings_elsewhere = _parse_rings_elsewhere(d.pop("rings_elsewhere", UNSET))


        page_held_number_data_item = cls(
            phone_number=phone_number,
            provider_number_id=provider_number_id,
            in_fcp=in_fcp,
            on_connection=on_connection,
            rings_elsewhere=rings_elsewhere,
        )


        page_held_number_data_item.additional_properties = d
        return page_held_number_data_item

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
