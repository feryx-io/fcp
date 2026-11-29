from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="LocationDialPlanView")



@_attrs_define
class LocationDialPlanView:
    """ A location's dial plan, as the API shows it.

        Attributes:
            extension_length (int | None | Unset):
            operator (None | str | Unset):
            site_code (None | str | Unset):
            outside_prefix (None | str | Unset):
            served_by_site (None | str | Unset): The hybrid site whose stack serves the location's phones
                (`docs/LOCATION_DIAL_PLANS.md` L4); unset, the cloud.
     """

    extension_length: int | None | Unset = UNSET
    operator: None | str | Unset = UNSET
    site_code: None | str | Unset = UNSET
    outside_prefix: None | str | Unset = UNSET
    served_by_site: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        extension_length: int | None | Unset
        if isinstance(self.extension_length, Unset):
            extension_length = UNSET
        else:
            extension_length = self.extension_length

        operator: None | str | Unset
        if isinstance(self.operator, Unset):
            operator = UNSET
        else:
            operator = self.operator

        site_code: None | str | Unset
        if isinstance(self.site_code, Unset):
            site_code = UNSET
        else:
            site_code = self.site_code

        outside_prefix: None | str | Unset
        if isinstance(self.outside_prefix, Unset):
            outside_prefix = UNSET
        else:
            outside_prefix = self.outside_prefix

        served_by_site: None | str | Unset
        if isinstance(self.served_by_site, Unset):
            served_by_site = UNSET
        else:
            served_by_site = self.served_by_site


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
        })
        if extension_length is not UNSET:
            field_dict["extension_length"] = extension_length
        if operator is not UNSET:
            field_dict["operator"] = operator
        if site_code is not UNSET:
            field_dict["site_code"] = site_code
        if outside_prefix is not UNSET:
            field_dict["outside_prefix"] = outside_prefix
        if served_by_site is not UNSET:
            field_dict["served_by_site"] = served_by_site

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        def _parse_extension_length(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        extension_length = _parse_extension_length(d.pop("extension_length", UNSET))


        def _parse_operator(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        operator = _parse_operator(d.pop("operator", UNSET))


        def _parse_site_code(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        site_code = _parse_site_code(d.pop("site_code", UNSET))


        def _parse_outside_prefix(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        outside_prefix = _parse_outside_prefix(d.pop("outside_prefix", UNSET))


        def _parse_served_by_site(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        served_by_site = _parse_served_by_site(d.pop("served_by_site", UNSET))


        location_dial_plan_view = cls(
            extension_length=extension_length,
            operator=operator,
            site_code=site_code,
            outside_prefix=outside_prefix,
            served_by_site=served_by_site,
        )


        location_dial_plan_view.additional_properties = d
        return location_dial_plan_view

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
