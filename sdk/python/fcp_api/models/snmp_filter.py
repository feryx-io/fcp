from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="SnmpFilter")



@_attrs_define
class SnmpFilter:
    """ What a destination is sent (`docs/SNMP.md` §2.6). Empty, the default:
    every alarm and every typed notification, and the generic notification
    for every event outside the quiet families (call, media, registration,
    presence, line, sip, ivr, flow).

        Attributes:
            min_severity (None | str | Unset): The least severity sent: `critical`, `major`, `minor`, `warning`
                or `indeterminate`. A clear is sent when its raise was.
            include (list[str] | Unset): Sent though the default leaves them out: event types (`call.ended`),
                families (`call.*`) or trap names (`fcpNodeStarted`).
            exclude (list[str] | Unset): Never sent, in the same forms. Exclusion wins.
            tenants (list[str] | Unset): Only what concerns these tenants (and the platform's own, which
                concerns none). Empty: every tenant.
            service_kinds (list[str] | Unset): Only what comes from these service kinds (`call-manager`, `sbc`).
                Empty: every kind.
            sites (bool | Unset): Also what happens at the tenants' sites (`docs/SNMP.md` §2.8): their
                events and services, as they come up the link, marked `fcpSiteId`.
                Off: a cloud destination hears the cloud alone, a site's own NOC
                hearing its site.
     """

    min_severity: None | str | Unset = UNSET
    include: list[str] | Unset = UNSET
    exclude: list[str] | Unset = UNSET
    tenants: list[str] | Unset = UNSET
    service_kinds: list[str] | Unset = UNSET
    sites: bool | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        min_severity: None | str | Unset
        if isinstance(self.min_severity, Unset):
            min_severity = UNSET
        else:
            min_severity = self.min_severity

        include: list[str] | Unset = UNSET
        if not isinstance(self.include, Unset):
            include = self.include



        exclude: list[str] | Unset = UNSET
        if not isinstance(self.exclude, Unset):
            exclude = self.exclude



        tenants: list[str] | Unset = UNSET
        if not isinstance(self.tenants, Unset):
            tenants = self.tenants



        service_kinds: list[str] | Unset = UNSET
        if not isinstance(self.service_kinds, Unset):
            service_kinds = self.service_kinds



        sites = self.sites


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
        })
        if min_severity is not UNSET:
            field_dict["min_severity"] = min_severity
        if include is not UNSET:
            field_dict["include"] = include
        if exclude is not UNSET:
            field_dict["exclude"] = exclude
        if tenants is not UNSET:
            field_dict["tenants"] = tenants
        if service_kinds is not UNSET:
            field_dict["service_kinds"] = service_kinds
        if sites is not UNSET:
            field_dict["sites"] = sites

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        def _parse_min_severity(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        min_severity = _parse_min_severity(d.pop("min_severity", UNSET))


        include = cast(list[str], d.pop("include", UNSET))


        exclude = cast(list[str], d.pop("exclude", UNSET))


        tenants = cast(list[str], d.pop("tenants", UNSET))


        service_kinds = cast(list[str], d.pop("service_kinds", UNSET))


        sites = d.pop("sites", UNSET)

        snmp_filter = cls(
            min_severity=min_severity,
            include=include,
            exclude=exclude,
            tenants=tenants,
            service_kinds=service_kinds,
            sites=sites,
        )


        snmp_filter.additional_properties = d
        return snmp_filter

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
