from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="PstnAccountSettings")



@_attrs_define
class PstnAccountSettings:
    """ What an account is set to do, beside its credentials.

        Attributes:
            allowed_countries (list[str] | Unset): ISO 3166 alpha-2 codes a connection on this account may call (the
                provider's outbound allow-list; classes of service still apply).
            tls (bool | None | Unset): TLS and SRTP to the provider: unset follows `[pstn]` (on when every
                edge URI is TLS), set overrides it (Q4).
     """

    allowed_countries: list[str] | Unset = UNSET
    tls: bool | None | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        allowed_countries: list[str] | Unset = UNSET
        if not isinstance(self.allowed_countries, Unset):
            allowed_countries = self.allowed_countries



        tls: bool | None | Unset
        if isinstance(self.tls, Unset):
            tls = UNSET
        else:
            tls = self.tls


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
        })
        if allowed_countries is not UNSET:
            field_dict["allowed_countries"] = allowed_countries
        if tls is not UNSET:
            field_dict["tls"] = tls

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        allowed_countries = cast(list[str], d.pop("allowed_countries", UNSET))


        def _parse_tls(data: object) -> bool | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(bool | None | Unset, data)

        tls = _parse_tls(d.pop("tls", UNSET))


        pstn_account_settings = cls(
            allowed_countries=allowed_countries,
            tls=tls,
        )


        pstn_account_settings.additional_properties = d
        return pstn_account_settings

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
