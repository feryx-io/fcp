from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast

if TYPE_CHECKING:
  from ..models.site_configuration_node import SiteConfigurationNode





T = TypeVar("T", bound="SiteConfiguration")



@_attrs_define
class SiteConfiguration:
    """ A site's settings as its link last saw them: the site's admin keeps them
    (`docs/CONFIGURATION_IN_DATABASE.md` §5); the cloud only shows them.

        Attributes:
            version (int): The site's settings store version; 0 before anything was saved.
            nodes (list[SiteConfigurationNode] | Unset): Every node at the site that takes its settings from the site's
                admin, by id.
     """

    version: int
    nodes: list[SiteConfigurationNode] | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.site_configuration_node import SiteConfigurationNode # noqa: PLC0415
        version = self.version

        nodes: list[dict[str, Any]] | Unset = UNSET
        if not isinstance(self.nodes, Unset):
            nodes = []
            for nodes_item_data in self.nodes:
                nodes_item = nodes_item_data.to_dict()
                nodes.append(nodes_item)




        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "version": version,
        })
        if nodes is not UNSET:
            field_dict["nodes"] = nodes

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.site_configuration_node import SiteConfigurationNode # noqa: PLC0415
        d = dict(src_dict)
        version = d.pop("version")

        _nodes = d.pop("nodes", UNSET)
        nodes: list[SiteConfigurationNode] | Unset = UNSET
        if _nodes is not UNSET:
            nodes = []
            for nodes_item_data in _nodes:
                nodes_item = SiteConfigurationNode.from_dict(nodes_item_data)



                nodes.append(nodes_item)


        site_configuration = cls(
            version=version,
            nodes=nodes,
        )


        site_configuration.additional_properties = d
        return site_configuration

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
