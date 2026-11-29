from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="TenantDialPlanView")



@_attrs_define
class TenantDialPlanView:
    """ The tenant's dial plan, as the API shows it.

        Attributes:
            numbering (str): `tenant` (unique across the tenant) or `location` (site codes, L2).
            site_prefix (None | str | Unset):
            operator (None | str | Unset): A call target (`ext:100`, `queue:reception`, `user:<id>`, …).
            default_extension_length (int | None | Unset):
     """

    numbering: str
    site_prefix: None | str | Unset = UNSET
    operator: None | str | Unset = UNSET
    default_extension_length: int | None | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        numbering = self.numbering

        site_prefix: None | str | Unset
        if isinstance(self.site_prefix, Unset):
            site_prefix = UNSET
        else:
            site_prefix = self.site_prefix

        operator: None | str | Unset
        if isinstance(self.operator, Unset):
            operator = UNSET
        else:
            operator = self.operator

        default_extension_length: int | None | Unset
        if isinstance(self.default_extension_length, Unset):
            default_extension_length = UNSET
        else:
            default_extension_length = self.default_extension_length


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "numbering": numbering,
        })
        if site_prefix is not UNSET:
            field_dict["site_prefix"] = site_prefix
        if operator is not UNSET:
            field_dict["operator"] = operator
        if default_extension_length is not UNSET:
            field_dict["default_extension_length"] = default_extension_length

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        numbering = d.pop("numbering")

        def _parse_site_prefix(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        site_prefix = _parse_site_prefix(d.pop("site_prefix", UNSET))


        def _parse_operator(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        operator = _parse_operator(d.pop("operator", UNSET))


        def _parse_default_extension_length(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        default_extension_length = _parse_default_extension_length(d.pop("default_extension_length", UNSET))


        tenant_dial_plan_view = cls(
            numbering=numbering,
            site_prefix=site_prefix,
            operator=operator,
            default_extension_length=default_extension_length,
        )


        tenant_dial_plan_view.additional_properties = d
        return tenant_dial_plan_view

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
